//! Webhook-style ingestion: the push alternative to polling.
//!
//! AmericanAI runs on the desktop and cannot receive webhooks directly; a
//! future relay will forward deliveries. The relay (or any caller) must verify
//! the delivery signature with [`verify_webhook_signature`] against the raw
//! request body BEFORE calling [`IssueWatcher::ingest_webhook`]. Ingestion
//! goes through the same claim table as polling, so a delivery and a poll for
//! the same issue cannot both start work.
//!
//! Payload format: GitHub's (`issues`, `issue_comment`, `pull_request`
//! events). Everything textual in a payload is untrusted input.

use super::store::ClaimUpdate;
use super::watcher::{IssueResult, IssueWatcher};
use super::{ClaimState, IssueClaim, IssueSink};
use crate::accounts::ConnectedRepo;
use crate::error::{GitError, GitResult};
use crate::ids::RepositoryId;
use crate::provider::RepoRef;
use crate::untrusted::Untrusted;
use chrono::{DateTime, Utc};
use hmac::{Hmac, KeyInit, Mac};
use serde_json::Value;
use sha2::Sha256;

type HmacSha256 = Hmac<Sha256>;

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    // `from_str_radix` accepts a leading '+', so check every byte first.
    if !s.len().is_multiple_of(2) || !s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).ok())
        .collect()
}

/// The `X-Hub-Signature-256` value for `body`: `sha256=<hex hmac>`.
pub fn sign_webhook(secret: &[u8], body: &[u8]) -> GitResult<String> {
    let mut mac = HmacSha256::new_from_slice(secret)
        .map_err(|e| GitError::invalid(format!("webhook secret: {e}")))?;
    mac.update(body);
    Ok(format!("sha256={}", hex(&mac.finalize().into_bytes())))
}

/// Verify a delivery's `X-Hub-Signature-256` header against the raw body.
///
/// Constant-time comparison. Returns false for a missing prefix, malformed
/// hex, an empty secret or any mismatch - never an error a caller could
/// mistake for success.
pub fn verify_webhook_signature(secret: &[u8], body: &[u8], signature_header: &str) -> bool {
    if secret.is_empty() {
        return false;
    }
    let Some(sig) = signature_header
        .trim()
        .strip_prefix("sha256=")
        .and_then(unhex)
    else {
        return false;
    };
    let Ok(mut mac) = HmacSha256::new_from_slice(secret) else {
        return false;
    };
    mac.update(body);
    mac.verify_slice(&sig).is_ok()
}

/// What a delivery led to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WebhookOutcome {
    /// Nothing to do, with the reason (unwatched repository, irrelevant event/action).
    Ignored { reason: String },
    /// An `issues` event went through the pickup pipeline.
    Issue {
        repository_id: RepositoryId,
        issue_number: u64,
        result: IssueResult,
        warnings: Vec<String>,
    },
    /// A new comment on an issue or pull request. `body` is untrusted. `claim`
    /// is set when the issue is one we are working on, so the application can
    /// show the comment to the responsible employee as quoted data.
    Comment {
        repository_id: RepositoryId,
        issue_number: u64,
        on_pull_request: bool,
        author: String,
        body: Untrusted<String>,
        claim: Option<IssueClaim>,
    },
    /// A pull request changed. When it was merged, the matching claim and
    /// trace record have been updated.
    PullRequest {
        repository_id: RepositoryId,
        number: u64,
        action: String,
        merged: bool,
        claim: Option<IssueClaim>,
    },
}

fn ignored(reason: impl Into<String>) -> GitResult<WebhookOutcome> {
    Ok(WebhookOutcome::Ignored {
        reason: reason.into(),
    })
}

impl IssueWatcher {
    /// Ingest one delivery now. See [`ingest_webhook_at`](Self::ingest_webhook_at).
    pub async fn ingest_webhook(
        &self,
        event_name: &str,
        payload_json: &str,
        sink: &dyn IssueSink,
    ) -> GitResult<WebhookOutcome> {
        self.ingest_webhook_at(event_name, payload_json, sink, aai_core::now())
            .await
    }

    /// Handle a provider event (`issues`, `issue_comment`, `pull_request`).
    ///
    /// The caller must already have verified the signature. Deliveries for
    /// repositories that are not connected and watched are ignored.
    pub async fn ingest_webhook_at(
        &self,
        event_name: &str,
        payload_json: &str,
        sink: &dyn IssueSink,
        now: DateTime<Utc>,
    ) -> GitResult<WebhookOutcome> {
        let payload: Value = serde_json::from_str(payload_json)
            .map_err(|e| GitError::invalid(format!("webhook payload is not JSON: {e}")))?;
        let action = payload["action"].as_str().unwrap_or_default().to_string();
        let Some(full_name) = payload["repository"]["full_name"].as_str() else {
            return ignored("payload names no repository");
        };
        let repo_ref = RepoRef::parse(full_name)?;
        let candidates = self
            .repos
            .find_by_full_name(&repo_ref.owner, &repo_ref.name)
            .await?;
        if candidates.is_empty() {
            return ignored(format!("repository {full_name} is not connected"));
        }

        match event_name {
            "issues" => {
                if !matches!(
                    action.as_str(),
                    "opened"
                        | "reopened"
                        | "edited"
                        | "labeled"
                        | "unlabeled"
                        | "assigned"
                        | "unassigned"
                        | "closed"
                ) {
                    return ignored(format!("issues action '{action}' is not relevant"));
                }
                let issue = crate::provider::github::parse_issue(&payload["issue"])?;
                for repo in &candidates {
                    let Some(watch) = self
                        .watches
                        .for_repository(repo.id)
                        .await?
                        .filter(|w| w.enabled)
                    else {
                        continue;
                    };
                    let provider = self.provider_for(repo).await?;
                    let mut warnings = Vec::new();
                    let mut started = 0;
                    let result = self
                        .process_issue(
                            &watch,
                            repo,
                            provider.as_ref(),
                            &issue,
                            sink,
                            now,
                            &mut started,
                            &mut warnings,
                        )
                        .await?;
                    return Ok(WebhookOutcome::Issue {
                        repository_id: repo.id,
                        issue_number: issue.number,
                        result,
                        warnings,
                    });
                }
                ignored(format!("repository {full_name} has no enabled issue watch"))
            }
            "issue_comment" => {
                if action != "created" {
                    return ignored(format!("issue_comment action '{action}' is not relevant"));
                }
                let number = payload["issue"]["number"].as_u64().ok_or_else(|| {
                    GitError::invalid("issue_comment payload has no issue number")
                })?;
                let (repo, claim) = self.claimed_repo(&candidates, number, false).await?;
                Ok(WebhookOutcome::Comment {
                    repository_id: repo.id,
                    issue_number: number,
                    on_pull_request: payload["issue"]
                        .get("pull_request")
                        .is_some_and(|p| !p.is_null()),
                    author: payload["comment"]["user"]["login"]
                        .as_str()
                        .unwrap_or_default()
                        .to_string(),
                    body: Untrusted::new(
                        payload["comment"]["body"]
                            .as_str()
                            .unwrap_or_default()
                            .to_string(),
                    ),
                    claim,
                })
            }
            "pull_request" => {
                let pr = &payload["pull_request"];
                let number = pr["number"]
                    .as_u64()
                    .or_else(|| payload["number"].as_u64())
                    .ok_or_else(|| GitError::invalid("pull_request payload has no number"))?;
                let merged = action == "closed" && pr["merged"].as_bool().unwrap_or(false);
                let (repo, mut claim) = self.claimed_repo(&candidates, number, true).await?;
                if merged {
                    let merged_at = pr["merged_at"]
                        .as_str()
                        .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
                        .map(|d| d.with_timezone(&Utc))
                        .unwrap_or(now);
                    self.trace
                        .mark_merged(repo.id, number, pr["merge_commit_sha"].as_str(), merged_at)
                        .await?;
                    if let Some(c) = claim
                        .as_ref()
                        .filter(|c| c.state.can_become(ClaimState::Merged))
                    {
                        claim = Some(
                            self.advance_claim(
                                repo.id,
                                c.issue_number,
                                ClaimUpdate::to(ClaimState::Merged),
                            )
                            .await?
                            .claim,
                        );
                    }
                } else if action == "closed" {
                    // Closed without merging: the work is not done. The claim is
                    // left for the application to rework or abandon.
                    self.trace.mark_closed(repo.id, number).await?;
                }
                Ok(WebhookOutcome::PullRequest {
                    repository_id: repo.id,
                    number,
                    action,
                    merged,
                    claim,
                })
            }
            other => ignored(format!("event '{other}' is not handled")),
        }
    }

    /// Among the connected repositories with this name, the one holding a claim
    /// for the issue (or pull request) number; otherwise the first.
    async fn claimed_repo<'a>(
        &self,
        candidates: &'a [ConnectedRepo],
        number: u64,
        by_pull_request: bool,
    ) -> GitResult<(&'a ConnectedRepo, Option<IssueClaim>)> {
        for repo in candidates {
            let claim = if by_pull_request {
                self.claims.for_pull_request(repo.id, number).await?
            } else {
                self.claims.get(repo.id, number).await?
            };
            if claim.is_some() {
                return Ok((repo, claim));
            }
        }
        let first = candidates
            .first()
            .ok_or_else(|| GitError::invalid("no connected repository for webhook"))?;
        Ok((first, None))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signature_matches_the_published_github_example() {
        // Test vector from GitHub's "Validating webhook deliveries" documentation.
        let secret = b"It's a Secret to Everybody";
        let body = b"Hello, World!";
        let expected = "sha256=757107ea0eb2509fc211221cce984b8a37570b6d7586c22c46f4379c8b043e17";
        assert_eq!(sign_webhook(secret, body).unwrap(), expected);
        assert!(verify_webhook_signature(secret, body, expected));
    }

    #[test]
    fn tampered_or_malformed_signatures_are_rejected() {
        let secret = b"s3cret";
        let body = br#"{"action":"opened"}"#;
        let good = sign_webhook(secret, body).unwrap();
        assert!(verify_webhook_signature(secret, body, &good));
        assert!(verify_webhook_signature(
            secret,
            body,
            &format!("  {good}  ")
        ));
        assert!(
            !verify_webhook_signature(secret, br#"{"action":"closed"}"#, &good),
            "body changed"
        );
        assert!(
            !verify_webhook_signature(b"other", body, &good),
            "wrong secret"
        );
        assert!(
            !verify_webhook_signature(secret, body, good.trim_start_matches("sha256=")),
            "missing prefix"
        );
        assert!(
            !verify_webhook_signature(secret, body, "sha256=zz"),
            "not hex"
        );
        assert!(!verify_webhook_signature(secret, body, "sha256="), "empty");
        assert!(
            !verify_webhook_signature(secret, body, &good[..good.len() - 2]),
            "truncated"
        );
        assert!(
            !verify_webhook_signature(secret, body, &format!("sha1={}", &good[7..])),
            "wrong algorithm"
        );
        assert!(
            !verify_webhook_signature(b"", body, &sign_webhook(b"", body).unwrap_or_default()),
            "empty secret never verifies"
        );
    }

    #[test]
    fn hex_parse_rejects_sign_characters() {
        assert_eq!(unhex("0aFF"), Some(vec![0x0a, 0xff]));
        assert_eq!(unhex("+a"), None, "from_str_radix accepts a leading '+'");
        assert_eq!(unhex("-a"), None);
        assert_eq!(unhex("a "), None);

        // A real signature whose byte "0x" is rewritten as "+x" parses to the
        // same bytes under a lax parser; it must not verify.
        let secret = b"s3cret";
        let (body, sig, pos) = (0u32..)
            .find_map(|n| {
                let body = format!("payload {n}");
                let sig = sign_webhook(secret, body.as_bytes()).unwrap();
                let hex_part = &sig["sha256=".len()..];
                (0..hex_part.len())
                    .step_by(2)
                    .find(|&i| hex_part.as_bytes()[i] == b'0')
                    .map(|i| (body, sig, i + "sha256=".len()))
            })
            .unwrap();
        let forged = format!("{}+{}", &sig[..pos], &sig[pos + 1..]);
        let body = body.as_bytes();
        assert!(!verify_webhook_signature(secret, body, &forged));
    }
}
