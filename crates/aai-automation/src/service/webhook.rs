//! The webhook request handler. The application's HTTP listener calls it with
//! the path token, the request headers and the raw body, and answers with
//! [`WebhookResult::http_status`].

use super::AutomationService;
use super::trigger::TriggerOutcome;
use crate::error::AutomationResult;
use crate::model::{Trigger, TriggerInfo, TriggerKind, Workflow};
use crate::store::{Guard, WorkflowFilter};
use crate::webhook::{
    DELIVERY_HEADERS, GITHUB_SIGNATURE_HEADER, SIGNATURE_HEADER, TIMESTAMP_HEADER, WebhookResult,
    constant_time_eq, header, safe_headers, verify,
};
use serde_json::{Value, json};

impl AutomationService {
    /// Handle one webhook request.
    ///
    /// Checks, in order: body size, path token (compared in constant time
    /// against every webhook workflow, without stopping at a match), timestamp
    /// freshness when a timestamp header is present, HMAC-SHA256 signature
    /// when the workflow names a secret, replay, and finally the usual
    /// admission rules. Only then is a run queued. The workflow sees
    /// `trigger.payload.body` (parsed JSON, or the text when it is not JSON)
    /// and `trigger.payload.headers` (lower-cased, credentials removed).
    ///
    /// `Err` means the request could not be processed (storage failure); the
    /// listener should answer 500.
    pub async fn handle_webhook(
        &self,
        token: &str,
        headers: &[(String, String)],
        body: &[u8],
    ) -> AutomationResult<WebhookResult> {
        let limit = self.inner.config.max_webhook_body_bytes;
        if body.len() > limit {
            return Ok(WebhookResult::PayloadTooLarge { limit });
        }
        let Some(wf) = self.workflow_for_token(token).await? else {
            return Ok(WebhookResult::NotFound);
        };
        let Trigger::Webhook { secret_ref, .. } = &wf.spec.trigger else {
            return Ok(WebhookResult::NotFound);
        };
        let now = self.now();

        let timestamp = match header(headers, TIMESTAMP_HEADER) {
            None => None,
            Some(raw) => match raw.trim().parse::<i64>() {
                Ok(ts) => {
                    if (now.timestamp() - ts).abs()
                        > self.inner.config.webhook_timestamp_tolerance.num_seconds()
                    {
                        return Ok(WebhookResult::Unauthorized {
                            reason: "the request timestamp is too far from the current time".into(),
                        });
                    }
                    Some(ts)
                }
                Err(_) => {
                    return Ok(WebhookResult::Unauthorized {
                        reason: "the timestamp header is not a unix time".into(),
                    });
                }
            },
        };

        let mut replay_key = DELIVERY_HEADERS
            .iter()
            .find_map(|h| header(headers, h))
            .map(|id| format!("delivery:{}", id.trim()));
        if let Some(reference) = secret_ref {
            let secret = match self.inner.secrets.lookup(reference).await {
                Ok(Some(secret)) if !secret.is_empty() => secret,
                Ok(_) => {
                    tracing::error!(workflow = %wf.id, "automation: webhook signing secret is not in the secret store; request refused");
                    return Ok(WebhookResult::Unauthorized {
                        reason: "the signing secret for this webhook is not available".into(),
                    });
                }
                Err(e) => {
                    tracing::error!(workflow = %wf.id, error = %e, "automation: secret store failed; webhook request refused");
                    return Ok(WebhookResult::Unauthorized {
                        reason: "the signing secret for this webhook is not available".into(),
                    });
                }
            };
            let Some(signature) = header(headers, SIGNATURE_HEADER)
                .or_else(|| header(headers, GITHUB_SIGNATURE_HEADER))
            else {
                return Ok(WebhookResult::Unauthorized {
                    reason: "the request is not signed".into(),
                });
            };
            if !verify(&secret, timestamp, body, signature) {
                return Ok(WebhookResult::Unauthorized {
                    reason: "the signature does not match".into(),
                });
            }
            // A valid signature identifies the request better than any
            // unsigned header an attacker could vary.
            replay_key = Some(format!(
                "signature:{}",
                signature.trim().to_ascii_lowercase()
            ));
        }

        let body_value = match serde_json::from_slice::<Value>(body) {
            Ok(v) => v,
            Err(_) => Value::String(String::from_utf8_lossy(body).into_owned()),
        };
        let trigger = TriggerInfo {
            kind: TriggerKind::Webhook,
            payload: json!({"body": body_value, "headers": safe_headers(headers)}),
            event: None,
            actor: None,
        };
        if !self.stopped()
            && let Some(reason) = self.check_hold(&wf, TriggerKind::Webhook).await?
        {
            // Not recorded for replay protection: the sender may deliver it
            // again once the hold is over.
            return Ok(WebhookResult::Held {
                workflow_id: wf.id,
                reason,
            });
        }
        let guard = match replay_key {
            Some(replay_key) => Guard::Webhook { replay_key },
            None => Guard::None,
        };
        Ok(match self.admit(&wf, trigger, guard).await? {
            TriggerOutcome::Started(run) => WebhookResult::Accepted {
                workflow_id: wf.id,
                run_id: run.id,
            },
            TriggerOutcome::Skipped(super::SkipReason::Duplicate) => WebhookResult::Replayed,
            TriggerOutcome::Skipped(reason) => WebhookResult::Skipped {
                workflow_id: wf.id,
                reason,
            },
        })
    }

    /// Find the enabled webhook workflow with this token. Every candidate is
    /// compared, in constant time, whether or not an earlier one matched, so
    /// response time does not reveal how much of a guess was right.
    async fn workflow_for_token(&self, token: &str) -> AutomationResult<Option<Workflow>> {
        let candidates = self
            .store()
            .list_workflows(&WorkflowFilter {
                company: None,
                enabled: Some(true),
                trigger: Some(TriggerKind::Webhook),
            })
            .await?;
        let mut found = None;
        for wf in candidates {
            let matches = match &wf.spec.trigger {
                Trigger::Webhook {
                    token: expected, ..
                } => constant_time_eq(expected.as_bytes(), token.as_bytes()),
                _ => false,
            };
            if matches && self.run_after(wf.id).await?.is_none() {
                found = Some(wf);
            }
        }
        Ok(found)
    }
}
