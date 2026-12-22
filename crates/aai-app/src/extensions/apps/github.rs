//! GitHub is one connection, not two.
//!
//! A person connects GitHub once, with the account in `repos/github_account.rs`.
//! The tools the Marketplace app gives employees use the token of that account.
//! MCP servers may only read credentials under `mcp.` (see `McpSecrets`), so
//! the app keeps its own entry in the credential store and this module keeps
//! that entry in step: a replaced token is replaced there too, and
//! disconnecting the account takes the tools away. What employees reach with
//! that token is limited in `github_gate`.
//!
//! A tool connection made before this, with a token of its own, keeps working
//! until the owner chooses the account's token for it.

use super::AppConnectionView;
use crate::AppCore;
use aai_core::{CoreError, CoreResult};
use aai_git::{GitAccount, GitAccountId, ProviderKind};
use aai_security::{Action, Actor, Resource};
use serde::Serialize;
use serde_json::json;
use std::collections::BTreeSet;
use std::path::PathBuf;

/// The app's id in the catalogue.
pub const GITHUB_APP: &str = "github";
/// The app's one credential.
pub(super) const GITHUB_NEED: &str = "token";

/// A repository that leaves the app together with its account.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct GithubUseRepository {
    pub full_name: String,
    /// The copy on this computer. Disconnecting does not touch it.
    pub folder: Option<PathBuf>,
}

/// What stops working when an account is disconnected.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct GithubUse {
    pub repositories: Vec<GithubUseRepository>,
    /// Names of the automations that wait for something in these repositories.
    pub automations: Vec<String>,
    /// Names of the channels that get updates about them.
    pub channels: Vec<String>,
    /// Employees' GitHub tools use this account.
    pub employee_tools: bool,
}

impl AppCore {
    /// Whether a GitHub account is connected, whatever its tools are used for.
    pub(super) async fn github_signed_in(&self) -> CoreResult<bool> {
        self.git_signed_in(ProviderKind::GitHub).await
    }

    /// Whether a Forgejo account is connected.
    pub(crate) async fn forgejo_signed_in(&self) -> CoreResult<bool> {
        self.git_signed_in(ProviderKind::Forgejo).await
    }

    async fn git_signed_in(&self, provider: ProviderKind) -> CoreResult<bool> {
        let accounts = self.git.list_accounts().await?;
        Ok(accounts
            .iter()
            .any(|a| a.provider == provider && a.has_token))
    }

    /// The token of a connected account, for the app's tools. Sharing it is
    /// the decision of someone who may manage accounts. A token of another
    /// server (GitHub Enterprise) is never sent to GitHub's hosted tools.
    pub(super) async fn github_token_for_tools(
        &self,
        actor: &Actor,
        id: GitAccountId,
    ) -> CoreResult<String> {
        self.security
            .require(actor, Action::AccountManage, &Resource::Account(None))
            .await?;
        let account = self.github_account(id).await?;
        if account.provider != ProviderKind::GitHub || account.base_url.is_some() {
            return Err(CoreError::Invalid(
                "only an account of github.com can be used for GitHub's tools".into(),
            ));
        }
        self.git_tokens.get(&account.token_ref())?.ok_or_else(|| {
            CoreError::Conflict("this account has no token; replace its token first".into())
        })
    }

    async fn github_account(&self, id: GitAccountId) -> CoreResult<GitAccount> {
        self.git
            .list_accounts()
            .await?
            .into_iter()
            .find(|a| a.id == id)
            .ok_or_else(|| CoreError::not_found("git account", id))
    }

    /// Let the employees' GitHub tools, connected with a token of their own,
    /// use a connected account instead. What the owner reviewed and approved
    /// stays as it is; only the credential changes.
    pub async fn github_tools_use_account(
        &self,
        actor: &Actor,
        id: GitAccountId,
    ) -> CoreResult<AppConnectionView> {
        let token = self.github_token_for_tools(actor, id).await?;
        let mut all = self.app_connections().await?;
        let record = all
            .get_mut(GITHUB_APP)
            .ok_or_else(|| CoreError::not_found("app connection", GITHUB_APP))?;
        self.authorise_mcp(
            actor,
            "github_tools_account",
            json!({ "app": GITHUB_APP, "git_account": id }),
        )
        .await?;
        // The record first: from here on every call is checked against the
        // company's repositories (`github_gate`), so the account's token is
        // never in use without that check.
        let before = record.git_account.replace(id);
        let record = record.clone();
        self.save_app_connections(&all).await?;
        let stored = self.write_github_tools_token(&record, &token).await;
        self.audit_mcp_failure(actor, "github_tools_account", &stored)
            .await;
        // Back to what it was, but only if the new token is certainly not in use.
        let kept_old = record.secret_refs.iter().all(|r| {
            self.secrets
                .get(r)
                .is_ok_and(|kept| kept.as_deref() != Some(token.as_str()))
        });
        if stored.is_err() && kept_old {
            if let Some(r) = all.get_mut(GITHUB_APP) {
                r.git_account = before;
            }
            self.save_app_connections(&all).await?;
        }
        stored?;
        self.app_connection_view(&record).await
    }

    /// After an account's token was replaced: the tools use the new one too.
    pub(crate) async fn github_tools_follow(&self, id: GitAccountId) -> CoreResult<()> {
        let all = self.app_connections().await?;
        let Some(record) = all.get(GITHUB_APP).filter(|r| r.git_account == Some(id)) else {
            return Ok(());
        };
        let account = self.github_account(id).await?;
        let token = self
            .git_tokens
            .get(&account.token_ref())?
            .ok_or_else(|| CoreError::Internal("the replaced token was not found".into()))?;
        self.write_github_tools_token(record, &token).await
    }

    async fn write_github_tools_token(
        &self,
        record: &super::AppConnection,
        token: &str,
    ) -> CoreResult<()> {
        for reference in &record.secret_refs {
            self.secrets.set(reference, token).map_err(|e| {
                CoreError::Internal(format!("the credential store did not keep the value: {e}"))
            })?;
        }
        // An open connection still holds the old token; the next call opens a new one.
        match self.mcp.disconnect(record.server_id).await {
            Ok(()) | Err(aai_mcp::McpError::NotFound { .. }) => Ok(()),
            Err(e) => Err(e.into()),
        }
    }

    /// Whether the employees' GitHub tools use this account.
    pub(crate) async fn github_tools_use(&self, id: GitAccountId) -> CoreResult<bool> {
        let all = self.app_connections().await?;
        Ok(all
            .get(GITHUB_APP)
            .is_some_and(|r| r.git_account == Some(id)))
    }

    /// What stops working when this account is disconnected, to say so before
    /// it happens. Asks nobody and changes nothing.
    pub async fn github_account_use(
        &self,
        actor: &Actor,
        id: GitAccountId,
    ) -> CoreResult<GithubUse> {
        self.security
            .require(actor, Action::AccountManage, &Resource::Account(None))
            .await?;
        self.github_account(id).await?;
        let repos: Vec<_> = self
            .git
            .list_repositories()
            .await?
            .into_iter()
            .filter(|r| r.account_id == Some(id))
            .collect();
        let ids: BTreeSet<String> = repos.iter().map(|r| r.id.to_string()).collect();
        let mut automations = Vec::new();
        for watch in self.github_watches().await? {
            if ids.contains(&watch.repository_id.to_string()) {
                automations.push(self.automation.get(watch.workflow_id).await?.spec.name);
            }
        }
        let channels = self
            .update_posts()?
            .list()
            .await?
            .into_iter()
            .filter(|p| {
                p.repositories
                    .iter()
                    .any(|r| ids.contains(&r.repository_id.to_string()))
            })
            .map(|p| p.name)
            .collect();
        Ok(GithubUse {
            repositories: repos
                .into_iter()
                .map(|r| GithubUseRepository {
                    full_name: r.full_name(),
                    folder: r.local_path,
                })
                .collect(),
            automations,
            channels,
            employee_tools: self.github_tools_use(id).await?,
        })
    }
}
