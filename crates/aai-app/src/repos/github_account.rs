//! Connecting a GitHub account with a personal access token.
//!
//! The token goes from the form to the operating system's credential store
//! (through [`aai_git::TokenStore`]) and nowhere else: it is not in any
//! value returned here, in the audit trail, in an event or in an error.
//! Every step needs the account permission of a signed-in person.
//!
//! Signing in with the browser (GitHub's device flow) can be added beside
//! [`AppCore::connect_github`]: it also ends in a token to store, and the
//! check and the screens stay as they are. It needs an OAuth app that the
//! owner registers on GitHub.

use crate::AppCore;
use crate::change_audit::ChangeRecord;
use crate::extensions::apps::GITHUB_APP;
use aai_core::{CoreError, CoreResult};
use aai_git::provider::RepoQuery;
use aai_git::service::{
    AccountAccess, CLASSIC_TOKENS_PAGE, NEW_TOKEN_PAGE, NewGitAccount, TOKENS_PAGE, TokenKind,
};
use aai_git::{GitAccount, GitAccountId, GitError, ProviderKind};
use aai_security::{Action, Actor, Resource};
use serde::{Deserialize, Serialize};
use serde_json::json;

/// Why a token was not connected. Nothing was kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum GithubRefusal {
    /// Not a GitHub personal access token; it was not sent anywhere.
    NotAToken,
    /// GitHub does not accept it: mistyped, expired or revoked.
    Rejected,
    /// A replacement token of another GitHub login.
    OtherLogin,
    /// GitHub asked to wait.
    RateLimited,
    /// GitHub could not be reached.
    Offline,
}

fn refusal(e: &GitError) -> Option<GithubRefusal> {
    match e {
        GitError::Auth(_) => Some(GithubRefusal::Rejected),
        GitError::Conflict(_) => Some(GithubRefusal::OtherLogin),
        GitError::RateLimited { .. } => Some(GithubRefusal::RateLimited),
        GitError::Network(_) | GitError::Server { .. } => Some(GithubRefusal::Offline),
        _ => None,
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum GithubConnection {
    Connected {
        account: GitAccount,
        /// `None`: connected, but GitHub did not answer the follow-up check.
        access: Option<Box<AccountAccess>>,
    },
    Refused {
        reason: GithubRefusal,
    },
}

/// The GitHub pages the app opens. An id, so the webview cannot have any
/// other address opened.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GithubPage {
    NewToken,
    Tokens,
    ClassicTokens,
}

impl GithubPage {
    fn address(self) -> &'static str {
        match self {
            Self::NewToken => NEW_TOKEN_PAGE,
            Self::Tokens => TOKENS_PAGE,
            Self::ClassicTokens => CLASSIC_TOKENS_PAGE,
        }
    }
}

/// Git accounts belong to the whole app, like AI accounts.
const ACCOUNTS: Resource = Resource::Account(None);

impl AppCore {
    /// Check a pasted token with GitHub, store it and connect the account.
    /// With `replace`, the token takes the place of that account's old one
    /// and its repositories stay connected.
    pub async fn connect_github(
        &self,
        actor: &Actor,
        token: &str,
        replace: Option<GitAccountId>,
    ) -> CoreResult<GithubConnection> {
        self.connect_github_at(actor, token, replace, None).await
    }

    /// `base_url` is only for tests: a local stand-in for GitHub.
    async fn connect_github_at(
        &self,
        actor: &Actor,
        token: &str,
        replace: Option<GitAccountId>,
        base_url: Option<String>,
    ) -> CoreResult<GithubConnection> {
        let change = match replace {
            Some(_) => "github_token_replace",
            None => "github_connect",
        };
        let checks = [(
            Action::AccountManage,
            ACCOUNTS,
            json!({ "change": change, "git_account": replace }),
        )];
        let mut refused = None;
        let result = self
            .audited(actor, &checks, async {
                if TokenKind::of(token).is_none() {
                    refused = Some(GithubRefusal::NotAToken);
                    return Err(CoreError::Invalid(
                        "this is not a GitHub personal access token".into(),
                    ));
                }
                let connected = match replace {
                    Some(id) => self.git.rotate_token(id, token).await,
                    None => {
                        self.git
                            .connect_account(NewGitAccount {
                                provider: ProviderKind::GitHub,
                                display_name: String::new(),
                                base_url,
                                token: token.to_string(),
                            })
                            .await
                    }
                };
                connected.map_err(|e| {
                    refused = refusal(&e);
                    CoreError::from(e)
                })
            })
            .await;
        let account = match (result, refused) {
            (Ok(account), _) => account,
            (Err(_), Some(reason)) => return Ok(GithubConnection::Refused { reason }),
            (Err(e), None) => return Err(e),
        };
        // The entry above was written before GitHub named the account.
        self.record_change(
            actor,
            ChangeRecord::new("git.account.connect", "git_account")
                .id(account.id)
                .details(json!({
                    "provider": "github",
                    "login": account.login,
                    "replaced_token": replace.is_some(),
                })),
        )
        .await;
        if replace.is_some() {
            self.github_tools_follow(account.id).await.map_err(|e| {
                CoreError::Internal(format!(
                    "the new token is connected, but the employees' GitHub tools still use the old one ({e}); replace the token once more"
                ))
            })?;
        }
        let access = match self.git.account_access(account.id).await {
            Ok(access) => Some(Box::new(access)),
            Err(error) => {
                tracing::warn!(%error, "a GitHub account was connected but its rights could not be checked");
                None
            }
        };
        Ok(GithubConnection::Connected { account, access })
    }

    /// What the last check found for a connected account. GitHub is not asked.
    pub async fn github_saved_access(
        &self,
        actor: &Actor,
        id: GitAccountId,
    ) -> CoreResult<Option<AccountAccess>> {
        self.security
            .require(actor, Action::AccountManage, &ACCOUNTS)
            .await?;
        Ok(self.git.saved_account_access(id).await?)
    }

    /// The repositories ("owner/name") an account reaches now, to pick one
    /// from. Only lists them: no right is tried.
    pub async fn github_repositories(
        &self,
        actor: &Actor,
        id: GitAccountId,
    ) -> CoreResult<Vec<String>> {
        self.security
            .require(actor, Action::AccountManage, &ACCOUNTS)
            .await?;
        let query = RepoQuery {
            per_page: Some(100),
            ..RepoQuery::default()
        };
        let page = self.git.list_remote_repositories(id, &query).await?;
        Ok(page.items.into_iter().map(|r| r.full_name).collect())
    }

    /// Ask GitHub again what a connected account reaches and may do, and keep
    /// the answer.
    pub async fn github_access(
        &self,
        actor: &Actor,
        id: GitAccountId,
    ) -> CoreResult<AccountAccess> {
        self.security
            .require(actor, Action::AccountManage, &ACCOUNTS)
            .await?;
        Ok(self.git.account_access(id).await?)
    }

    /// Delete the stored token and forget the account and its repository
    /// connections, and take away the employees' GitHub tools when they use
    /// this account. Cloned folders stay. The token itself lives on at GitHub
    /// until the person revokes it there; the screen says so.
    pub async fn disconnect_github(&self, actor: &Actor, id: GitAccountId) -> CoreResult<()> {
        self.security
            .require(actor, Action::AccountManage, &ACCOUNTS)
            .await?;
        let account = self
            .git
            .list_accounts()
            .await?
            .into_iter()
            .find(|a| a.id == id)
            .ok_or_else(|| CoreError::not_found("git account", id))?;
        let checks = [(
            Action::AccountManage,
            ACCOUNTS,
            json!({ "change": "github_disconnect", "git_account": id, "login": account.login }),
        )];
        // The tools first: if that fails, the account is still there to try again.
        if self.github_tools_use(id).await? {
            self.app_disconnect(actor, GITHUB_APP).await?;
        }
        self.audited(actor, &checks, async {
            self.git.remove_account(id).await?;
            Ok(())
        })
        .await?;
        self.record_change(
            actor,
            ChangeRecord::new("git.account.disconnect", "git_account")
                .id(id)
                .details(json!({ "provider": "github", "login": account.login })),
        )
        .await;
        Ok(())
    }

    /// Open one of GitHub's own token pages in the person's browser.
    pub async fn open_github_page(&self, actor: &Actor, page: GithubPage) -> CoreResult<()> {
        self.security
            .require(actor, Action::AccountManage, &ACCOUNTS)
            .await?;
        aai_oauth::open_in_browser(page.address()).map_err(|e| CoreError::Internal(e.to_string()))
    }
}

#[cfg(test)]
#[path = "github_account_tests.rs"]
mod tests;
