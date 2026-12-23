//! Connecting a git account with a pasted token: the steps GitHub and
//! Forgejo share. The token goes from the form to the credential store
//! (through [`aai_git::TokenStore`]) and nowhere else: it is in no value
//! returned here, no audit entry, no event and no error.

use super::github_account::ACCOUNTS;
use crate::AppCore;
use crate::change_audit::ChangeRecord;
use aai_core::{CoreError, CoreResult};
use aai_git::service::{AccountAccess, NewGitAccount};
use aai_git::{GitAccount, GitAccountId, GitError, ProviderKind};
use aai_security::{Action, Actor};
use serde_json::json;

/// One token to check and keep.
pub(super) struct TokenConnect<'a> {
    pub provider: ProviderKind,
    /// The provider's API address; `None` for the hosted service.
    pub base_url: Option<String>,
    pub token: &'a str,
    /// The account whose token this replaces. Its repositories stay connected.
    pub replace: Option<GitAccountId>,
}

/// A connected account and, when the provider answered the follow-up check,
/// what its token reaches and may do.
pub(super) type Connected = (GitAccount, Option<Box<AccountAccess>>);

impl AppCore {
    /// Check the token with the provider, store it and connect the account,
    /// audited as a change of accounts. `shape` refuses the token before it
    /// is sent anywhere; `refuse` turns a provider's answer into a reason
    /// shown on the form (anything else is an error). Nothing is kept when
    /// it is refused.
    pub(super) async fn connect_with_token<R: Copy + std::fmt::Debug>(
        &self,
        actor: &Actor,
        c: TokenConnect<'_>,
        shape: Option<R>,
        refuse: fn(&GitError) -> Option<R>,
    ) -> CoreResult<Result<Connected, R>> {
        let (name, label) = match c.provider {
            ProviderKind::Forgejo => ("forgejo", "Forgejo"),
            _ => ("github", "GitHub"),
        };
        let change = match c.replace {
            Some(_) => format!("{name}_token_replace"),
            None => format!("{name}_connect"),
        };
        let checks = [(
            Action::AccountManage,
            ACCOUNTS,
            json!({ "change": change, "git_account": c.replace }),
        )];
        let mut refused = None;
        let result = self
            .audited(actor, &checks, async {
                if let Some(reason) = shape {
                    refused = Some(reason);
                    return Err(CoreError::Invalid(format!(
                        "not sent to {label}: {reason:?}"
                    )));
                }
                let connected = match c.replace {
                    Some(id) => self.git.rotate_token(id, c.provider, c.token).await,
                    None => {
                        self.git
                            .connect_account(NewGitAccount {
                                provider: c.provider,
                                display_name: String::new(),
                                base_url: c.base_url.clone(),
                                token: c.token.to_string(),
                            })
                            .await
                    }
                };
                connected.map_err(|e| {
                    refused = refuse(&e);
                    CoreError::from(e)
                })
            })
            .await;
        let account = match (result, refused) {
            (Ok(account), _) => account,
            (Err(_), Some(reason)) => return Ok(Err(reason)),
            (Err(e), None) => return Err(e),
        };
        // The entry above was written before the provider named the account.
        self.record_change(
            actor,
            ChangeRecord::new("git.account.connect", "git_account")
                .id(account.id)
                .details(json!({
                    "provider": account.provider,
                    "login": account.login,
                    "replaced_token": c.replace.is_some(),
                })),
        )
        .await;
        if c.replace.is_some() {
            // Only GitHub accounts can be used by the employees' GitHub tools;
            // for any other account this finds nothing to do.
            self.github_tools_follow(account.id).await.map_err(|e| {
                CoreError::Internal(format!(
                    "the new token is connected, but the employees' GitHub tools still use the old one ({e}); replace the token once more"
                ))
            })?;
        }
        let access = match self.git.account_access(account.id).await {
            Ok(access) => Some(Box::new(access)),
            Err(error) => {
                tracing::warn!(%error, provider = name, "a git account was connected but its rights could not be checked");
                None
            }
        };
        Ok(Ok((account, access)))
    }
}
