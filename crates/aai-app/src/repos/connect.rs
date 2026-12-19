//! "Connect a repository": verify access, clone it into the folder the owner
//! chose, and record it with the default policy and templates.

use crate::AppCore;
use aai_core::{CoreError, CoreResult};
use aai_git::local::CloneOptions;
use aai_git::provider::MergeStrategy;
use aai_git::service::NewConnectedRepo;
use aai_git::{ConnectedRepo, GitAccountId, PrMode, RepoPolicy, Templates};
use aai_security::{Action, Actor, Resource};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// What the "Connect a repository" dialog sends.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConnectRepositoryInput {
    /// The git account to reach the host with. `None` for a repository with
    /// no hosting account (then `clone_url` is required and nothing is
    /// looked up on a host).
    #[serde(default)]
    pub account_id: Option<GitAccountId>,
    pub owner: String,
    pub name: String,
    /// Folder the repository is cloned into; it must not exist yet, or be empty.
    pub local_path: PathBuf,
    /// Clone from here instead of the host's clone URL (local-only repositories).
    #[serde(default)]
    pub clone_url: Option<String>,
}

/// The connected repository and what was set up for it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ConnectedRepository {
    pub repository: ConnectedRepo,
    /// The branch the clone has checked out.
    pub checked_out: String,
}

fn check_target(path: &Path) -> CoreResult<()> {
    if !path.is_absolute() {
        return Err(CoreError::Invalid(
            "the clone folder must be an absolute path".into(),
        ));
    }
    if path.exists() {
        let empty = std::fs::read_dir(path)
            .map_err(|e| CoreError::Invalid(format!("the clone folder cannot be read: {e}")))?
            .next()
            .is_none();
        if !empty {
            return Err(CoreError::Invalid(
                "the clone folder already exists and is not empty".into(),
            ));
        }
    }
    Ok(())
}

impl AppCore {
    /// Connect and clone a repository for a signed-in person. Nothing is
    /// left connected when the clone fails.
    pub async fn connect_repository(
        &self,
        actor: &Actor,
        input: ConnectRepositoryInput,
    ) -> CoreResult<ConnectedRepository> {
        self.security
            .require(actor, Action::SettingsChange, &Resource::App)
            .await?;
        check_target(&input.local_path)?;
        if input.account_id.is_none() && input.clone_url.is_none() {
            return Err(CoreError::Invalid(
                "a repository without a git account needs a clone URL".into(),
            ));
        }
        let repo = self
            .git
            .connect_repository(NewConnectedRepo {
                account_id: input.account_id,
                project_id: None,
                owner: input.owner.clone(),
                name: input.name.clone(),
                default_branch: None,
                local_path: None,
                pr_mode: PrMode::default(),
                merge_strategy: MergeStrategy::default(),
                policy: RepoPolicy::default(),
                templates: Templates::default(),
            })
            .await?;
        match self.clone_connected(&repo, &input).await {
            Ok(done) => {
                self.record_change(
                    actor,
                    crate::change_audit::ChangeRecord::new("git.repository.connect", "repository")
                        .id(repo.id)
                        .details(serde_json::json!({
                            "repository": repo.full_name(),
                            "checked_out": done.checked_out,
                        })),
                )
                .await;
                Ok(done)
            }
            Err(e) => {
                if let Err(undo) = self.git.disconnect_repository(repo.id).await {
                    tracing::error!(error = %undo, "a repository whose clone failed could not be disconnected again");
                }
                Err(e)
            }
        }
    }

    async fn clone_connected(
        &self,
        repo: &ConnectedRepo,
        input: &ConnectRepositoryInput,
    ) -> CoreResult<ConnectedRepository> {
        let url = match &input.clone_url {
            Some(u) => u.clone(),
            None => {
                self.git
                    .provider(repo)
                    .await?
                    .get_repository(&repo.repo_ref())
                    .await?
                    .clone_url
            }
        };
        let auth = self.git.git_auth(repo).await?;
        let clone = self
            .git
            .cli()
            .clone_repo(
                &url,
                &input.local_path,
                &CloneOptions {
                    branch: None,
                    depth: None,
                    auth,
                },
            )
            .await?;
        let checked_out = clone
            .current_branch()
            .await?
            .unwrap_or_else(|| repo.default_branch.clone());
        let mut saved = repo.clone();
        saved.local_path = Some(input.local_path.clone());
        self.git.update_repository(&saved).await?;
        Ok(ConnectedRepository {
            repository: saved,
            checked_out,
        })
    }
}
