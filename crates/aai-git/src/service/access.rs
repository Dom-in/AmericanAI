//! What a connected account's token can really do.
//!
//! A fine-grained token only reaches the repositories and rights its owner
//! picked on GitHub, and nothing in GitHub's API lists those rights. So each
//! right AmericanAI needs is tried on one repository with a request that
//! cannot change anything (see [`GitProvider::probe_right`]). What could not
//! be established is reported as unknown, never as granted.

use super::GitService;
use crate::error::{GitError, GitResult};
use crate::ids::GitAccountId;
use crate::provider::{GitProvider, RepoQuery, RepoRef, Repository};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// Repositories asked for; more are only said to exist.
const LISTED: u32 = 100;
/// Repositories tried before concluding that a token can change none of them.
const MAX_TRIED: usize = 8;

/// Where to create a fine-grained token with exactly the rights in
/// [`NEEDED_RIGHTS`] filled in (GitHub, "Pre-filling fine-grained personal
/// access token details using URL parameters"). Metadata is added by GitHub.
pub const NEW_TOKEN_PAGE: &str = "https://github.com/settings/personal-access-tokens/new?name=AmericanAI&description=Lets+AmericanAI+copy+code%2C+push+branches%2C+open+pull+requests+and+read+test+results&expires_in=90&contents=write&pull_requests=write&actions=read&issues=read&statuses=read";
/// Where fine-grained tokens are changed and revoked.
pub const TOKENS_PAGE: &str = "https://github.com/settings/personal-access-tokens";
/// Where classic tokens are changed and revoked.
pub const CLASSIC_TOKENS_PAGE: &str = "https://github.com/settings/tokens";

/// A right the features in this app need.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TokenRight {
    /// Contents, read and write: clone, fetch, push branches, merge.
    Contents,
    /// Pull requests, read and write: open them, label them, follow them.
    PullRequests,
    /// Actions, read: did the tests pass, and which step failed (aai-ciwatch).
    Actions,
    /// Issues, read: start automations from new issues and labels.
    Issues,
    /// Commit statuses, read: results of test services that report them.
    Statuses,
}

/// The smallest set the wired features use. Administration is left
/// out: branch protection is reported as unknown without it.
pub const NEEDED_RIGHTS: [TokenRight; 5] = [
    TokenRight::Contents,
    TokenRight::PullRequests,
    TokenRight::Actions,
    TokenRight::Issues,
    TokenRight::Statuses,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RightState {
    Granted,
    /// GitHub said this token lacks the right.
    Missing,
    /// Not established: nothing to try it on, or an unclear answer.
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RightCheck {
    pub right: TokenRight,
    pub state: RightState,
}

/// The two kinds of personal access token GitHub issues.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TokenKind {
    /// Limited to chosen repositories and rights.
    FineGrained,
    /// Reaches everything its scopes allow on the whole account.
    Classic,
}

impl TokenKind {
    /// By GitHub's documented prefixes. `None` for anything else, including
    /// tokens GitHub issued to another app (`gho_`, `ghu_`, `ghs_`).
    pub fn of(token: &str) -> Option<Self> {
        let token = token.trim();
        let (kind, rest) = if let Some(rest) = token.strip_prefix("github_pat_") {
            (Self::FineGrained, rest)
        } else {
            (Self::Classic, token.strip_prefix("ghp_")?)
        };
        let shaped = (20..=500).contains(&rest.len())
            && rest.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_');
        shaped.then_some(kind)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReachableRepository {
    pub full_name: String,
    pub private: bool,
}

/// What a token reaches and may do, as GitHub answered just now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountAccess {
    /// `None`: not one of the two known formats (an Enterprise server).
    pub token_kind: Option<TokenKind>,
    pub repositories: Vec<ReachableRepository>,
    /// GitHub has further repositories that are not in the list.
    pub more: bool,
    /// The repository the rights were tried on.
    pub tried_on: Option<String>,
    pub rights: Vec<RightCheck>,
    pub checked_at: DateTime<Utc>,
}

impl GitService {
    /// The result of the last [`account_access`](Self::account_access), from
    /// the database; nothing is asked. `None`: not checked yet.
    pub async fn saved_account_access(&self, id: GitAccountId) -> GitResult<Option<AccountAccess>> {
        self.require_account(id).await?;
        Ok(self.accounts.saved_access(id).await?)
    }

    /// Ask the provider what this account's stored token can reach and do,
    /// and keep the answer. Changes nothing there.
    pub async fn account_access(&self, id: GitAccountId) -> GitResult<AccountAccess> {
        let account = self.require_account(id).await?;
        let token_kind = self
            .tokens
            .get(&account.token_ref())?
            .as_deref()
            .and_then(TokenKind::of);
        let provider = self.providers.provider_for(&account)?;
        let page = provider
            .list_repositories(&RepoQuery {
                per_page: Some(LISTED),
                ..RepoQuery::default()
            })
            .await?;
        let (tried_on, rights) = try_rights(provider.as_ref(), &page.items).await?;
        let access = AccountAccess {
            token_kind,
            more: page.next.is_some(),
            repositories: page
                .items
                .into_iter()
                .map(|r| ReachableRepository {
                    full_name: r.full_name,
                    private: r.private,
                })
                .collect(),
            tried_on,
            rights,
            checked_at: aai_core::now(),
        };
        self.accounts.save_access(id, Some(&access)).await?;
        Ok(access)
    }
}

/// Find a repository the token may change, then try the other rights there.
///
/// GitHub may also list public repositories that were not chosen for the
/// token. Those refuse every change, so one refusal proves nothing: private
/// repositories go first, and "missing" is concluded only after all
/// candidates refused.
async fn try_rights(
    provider: &dyn GitProvider,
    repos: &[Repository],
) -> GitResult<(Option<String>, Vec<RightCheck>)> {
    let mut candidates: Vec<&Repository> =
        repos.iter().filter(|r| r.can_push && !r.archived).collect();
    candidates.sort_by_key(|r| !r.private);
    // With more public candidates than are tried, refusals stay inconclusive.
    let all_tried = candidates.len() <= MAX_TRIED;
    candidates.truncate(MAX_TRIED);
    let Some(first) = candidates.first().copied() else {
        let unknown = |right| RightCheck {
            right,
            state: RightState::Unknown,
        };
        return Ok((None, NEEDED_RIGHTS.map(unknown).to_vec()));
    };
    let mut home = first;
    let mut contents = if all_tried || first.private {
        RightState::Missing
    } else {
        RightState::Unknown
    };
    for repo in candidates {
        match probe(provider, repo, TokenRight::Contents).await? {
            RightState::Granted => {
                home = repo;
                contents = RightState::Granted;
                break;
            }
            RightState::Missing => {}
            // One unclear answer keeps the whole conclusion unclear.
            RightState::Unknown => contents = RightState::Unknown,
        }
    }
    let mut rights = vec![RightCheck {
        right: TokenRight::Contents,
        state: contents,
    }];
    for right in [
        TokenRight::PullRequests,
        TokenRight::Actions,
        TokenRight::Issues,
        TokenRight::Statuses,
    ] {
        rights.push(RightCheck {
            right,
            state: probe(provider, home, right).await?,
        });
    }
    Ok((Some(home.full_name.clone()), rights))
}

async fn probe(
    provider: &dyn GitProvider,
    repo: &Repository,
    right: TokenRight,
) -> GitResult<RightState> {
    match provider
        .probe_right(&RepoRef::new(&repo.owner, &repo.name), right)
        .await
    {
        // The token stopped working or GitHub wants a pause: the whole check
        // fails, rather than calling every right unknown.
        Err(e @ (GitError::Auth(_) | GitError::RateLimited { .. } | GitError::Network(_))) => {
            Err(e)
        }
        Err(e) => {
            tracing::debug!(error = %e, ?right, "a token right could not be established");
            Ok(RightState::Unknown)
        }
        Ok(state) => Ok(state),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_personal_tokens_are_recognised() {
        let body = "A1b2C3d4E5f6G7h8I9j0K1l2";
        assert_eq!(
            TokenKind::of(&format!(" github_pat_{body}_x\n")),
            Some(TokenKind::FineGrained)
        );
        assert_eq!(
            TokenKind::of(&format!("ghp_{body}")),
            Some(TokenKind::Classic)
        );
        for bad in [
            format!("gho_{body}"),
            format!("ghs_{body}"),
            format!("ghp_{body} {body}"),
            format!("sk-{body}"),
            "ghp_short".into(),
            "my-password".into(),
            String::new(),
        ] {
            assert_eq!(TokenKind::of(&bad), None, "{bad}");
        }
    }

    #[test]
    fn the_prefilled_page_asks_for_exactly_the_needed_rights() {
        let query = NEW_TOKEN_PAGE.split_once('?').unwrap().1;
        let rights: Vec<&str> = query
            .split('&')
            .filter(|p| p.ends_with("=read") || p.ends_with("=write") || p.ends_with("=admin"))
            .collect();
        assert_eq!(
            rights,
            [
                "contents=write",
                "pull_requests=write",
                "actions=read",
                "issues=read",
                "statuses=read"
            ]
        );
        assert_eq!(rights.len(), NEEDED_RIGHTS.len());
    }
}
