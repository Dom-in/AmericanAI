//! Connecting a Forgejo account (codeberg.org or a self-hosted instance)
//! with a personal access token.
//!
//! The same steps as GitHub (`account_connect.rs`): every step needs the
//! account permission of a signed-in person and is audited, the token goes
//! only to the credential store and to the instance it was made on, and
//! nothing is kept when the instance refuses it. Checking, listing
//! repositories and disconnecting use the account-wide functions in
//! `github_account.rs`, which serve any git account.
//!
//! The scopes a token needs are [`FORGEJO_SCOPES`]; Forgejo's own page for
//! making one is `<instance>/user/settings/applications`.

use super::account_connect::TokenConnect;
use super::github_account::ACCOUNTS;
use crate::AppCore;
use aai_core::{CoreError, CoreResult};
use aai_git::provider::{forgejo_api_base, forgejo_web_root, lacks_scope};
use aai_git::{GitAccount, GitAccountId, GitError, ProviderKind};
use aai_security::{Action, Actor};
use serde::{Deserialize, Serialize};

pub use aai_git::provider::FORGEJO_SCOPES;

/// Forgejo's page for making and deleting tokens, under the instance's address.
const TOKENS_PATH: &str = "user/settings/applications";

/// Why a token was not connected. Nothing was kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ForgejoRefusal {
    /// Not a usable server address (https, or http only on this computer).
    BadAddress,
    /// Not shaped like a Forgejo token (a GitHub token, say); it was not sent anywhere.
    NotAToken,
    /// The address answered, but not like a Forgejo server.
    NotForgejo,
    /// The token lacks a scope it needs to say whose it is (`read:user`).
    MissingScopes,
    /// The server does not accept it: mistyped, expired or deleted.
    Rejected,
    /// A replacement token of another login.
    OtherLogin,
    /// The server asked to wait.
    RateLimited,
    /// The server could not be reached.
    Offline,
}

fn refusal(e: &GitError) -> Option<ForgejoRefusal> {
    match e {
        GitError::Invalid(_) => Some(ForgejoRefusal::BadAddress),
        GitError::Auth(_) => Some(ForgejoRefusal::Rejected),
        GitError::Forbidden(m) if lacks_scope(m) => Some(ForgejoRefusal::MissingScopes),
        GitError::NotFound { .. } | GitError::Decode(_) => Some(ForgejoRefusal::NotForgejo),
        GitError::Conflict(_) => Some(ForgejoRefusal::OtherLogin),
        GitError::RateLimited { .. } => Some(ForgejoRefusal::RateLimited),
        GitError::Network(_) | GitError::Server { .. } => Some(ForgejoRefusal::Offline),
        _ => None,
    }
}

/// Whether a pasted value can be a Forgejo token. Forgejo issues 40 hex
/// characters; a little room is left for other lengths, but tokens of
/// GitHub (by its documented prefixes) are never sent to another server.
pub fn looks_like_forgejo_token(token: &str) -> bool {
    let t = token.trim();
    let github = ["ghp_", "github_pat_", "gho_", "ghu_", "ghs_", "ghr_"]
        .iter()
        .any(|p| t.starts_with(p));
    !github
        && (32..=256).contains(&t.len())
        && t.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum ForgejoConnection {
    Connected {
        account: GitAccount,
        /// `None`: connected, but the server did not answer the follow-up check.
        access: Option<Box<aai_git::service::AccountAccess>>,
    },
    Refused {
        reason: ForgejoRefusal,
    },
}

/// Whose token page to open: of an instance typed in, or of a connected account.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "for", rename_all = "snake_case")]
pub enum ForgejoTokensFor {
    Address { address: String },
    Account { account_id: GitAccountId },
}

impl AppCore {
    /// Check a pasted token with the Forgejo instance at `address`, store it
    /// and connect the account. With `replace`, the token takes the place of
    /// that account's old one on the account's own instance; `address` is
    /// then not used.
    pub async fn connect_forgejo(
        &self,
        actor: &Actor,
        address: Option<&str>,
        token: &str,
        replace: Option<GitAccountId>,
    ) -> CoreResult<ForgejoConnection> {
        let base = match replace {
            Some(_) => Ok(None),
            None => forgejo_api_base(address.unwrap_or_default()).map(Some),
        };
        let shape = match &base {
            Err(_) => Some(ForgejoRefusal::BadAddress),
            Ok(_) if !looks_like_forgejo_token(token) => Some(ForgejoRefusal::NotAToken),
            Ok(_) => None,
        };
        let connect = TokenConnect {
            provider: ProviderKind::Forgejo,
            base_url: base.unwrap_or_default(),
            token: token.trim(),
            replace,
        };
        Ok(
            match self
                .connect_with_token(actor, connect, shape, refusal)
                .await?
            {
                Ok((account, access)) => ForgejoConnection::Connected { account, access },
                Err(reason) => ForgejoConnection::Refused { reason },
            },
        )
    }

    /// Open the instance's own page for making and deleting tokens in the
    /// person's browser. Only an https address (or one on this computer).
    pub async fn open_forgejo_tokens(&self, actor: &Actor, of: ForgejoTokensFor) -> CoreResult<()> {
        self.security
            .require(actor, Action::AccountManage, &ACCOUNTS)
            .await?;
        let api = match of {
            ForgejoTokensFor::Address { address } => forgejo_api_base(&address)?,
            ForgejoTokensFor::Account { account_id } => {
                let account = self
                    .git
                    .list_accounts()
                    .await?
                    .into_iter()
                    .find(|a| a.id == account_id && a.provider == ProviderKind::Forgejo)
                    .ok_or_else(|| CoreError::not_found("Forgejo account", account_id))?;
                account
                    .base_url
                    .ok_or_else(|| CoreError::Invalid("this account has no address".into()))?
            }
        };
        let page = format!("{}{TOKENS_PATH}", forgejo_web_root(&api));
        aai_oauth::open_in_browser(&page).map_err(|e| CoreError::Internal(e.to_string()))
    }
}

#[cfg(test)]
#[path = "forgejo_account_tests.rs"]
mod tests;
