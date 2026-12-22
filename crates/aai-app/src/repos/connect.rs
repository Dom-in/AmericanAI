//! "Connect a repository": verify access, clone it into the folder the owner
//! chose, record it with the default policy and templates, then apply the
//! repository defaults of a template that names it (e.g. `Vonsek/AmericasM`:
//! the clone checks out `dev`, agents branch per change and open PRs into
//! `dev`).

use crate::AppCore;
use aai_core::id::{CompanyId, ProjectId};
use aai_core::{CoreError, CoreResult};
use aai_git::local::CloneOptions;
use aai_git::provider::MergeStrategy;
use aai_git::service::NewConnectedRepo;
use aai_git::{ConnectedRepo, GitAccountId, PrMode, RepoPolicy, RepositoryId, Templates};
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
    /// What to do with finished work: `true` opens the pull request by
    /// itself (the owner's standing permission, see `finish`), `false`
    /// prepares it. Without an answer nothing is recorded, and pull requests
    /// are only prepared.
    #[serde(default)]
    pub open_pull_requests: Option<bool>,
    /// The company that works in it. May be left out while there is only
    /// one; with several the owner is asked later.
    #[serde(default)]
    pub company_id: Option<CompanyId>,
    /// One project of that company, when only it uses the repository.
    #[serde(default)]
    pub project_id: Option<ProjectId>,
}

/// The connected repository and what was set up for it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ConnectedRepository {
    pub repository: ConnectedRepo,
    /// The branch the clone has checked out.
    pub checked_out: String,
    /// A template's repository defaults were applied (work branch, branch pattern).
    pub template_defaults_applied: bool,
    /// Why the template defaults could not be applied, when one matched.
    pub template_defaults_error: Option<String>,
    /// Why the answer about finished work could not be saved. The
    /// repository is connected; pull requests are only prepared.
    pub open_pull_requests_error: Option<String>,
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
        self.check_repository_home(input.company_id, input.project_id)
            .await?;
        check_target(&input.local_path)?;
        if input.account_id.is_none() && input.clone_url.is_none() {
            return Err(CoreError::Invalid(
                "a repository without a git account needs a clone URL".into(),
            ));
        }
        let defaults =
            super::template::defaults_for_repository(input.owner.trim(), input.name.trim());
        let repo = self
            .git
            .connect_repository(NewConnectedRepo {
                account_id: input.account_id,
                company_id: input.company_id,
                project_id: input.project_id,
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
        match self.clone_connected(&repo, &input, defaults).await {
            Ok(done) => {
                self.record_change(
                    actor,
                    crate::change_audit::ChangeRecord::new("git.repository.connect", "repository")
                        .id(repo.id)
                        .details(serde_json::json!({
                            "repository": repo.full_name(),
                            "company": done.repository.company_id,
                            "project": done.repository.project_id,
                            "checked_out": done.checked_out,
                        })),
                )
                .await;
                let done = self
                    .finish_connect(actor, done, input.open_pull_requests)
                    .await?;
                // It is connected either way; the next tick tries again.
                if let Err(e) = self.start_waiting_for_repository().await {
                    tracing::warn!(error = %e, "tasks waiting for a repository could not be started");
                }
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

    /// Download a connected repository that has no copy on this computer yet
    /// into `folder`. Tasks that waited for it start again.
    pub async fn repository_download(
        &self,
        actor: &Actor,
        id: RepositoryId,
        folder: PathBuf,
    ) -> CoreResult<ConnectedRepository> {
        self.require_repo_owner(actor).await?;
        let repo = self.git.get_repository(id).await?;
        // A folder that was deleted or moved since is no copy.
        if (repo.local_path.as_deref()).is_some_and(|p| p.join(".git").exists()) {
            return Err(CoreError::Conflict(format!(
                "{} is already on this computer",
                repo.full_name()
            )));
        }
        if repo.account_id.is_none() {
            return Err(CoreError::Invalid(format!(
                "{} has no git account to download it with; connect it again",
                repo.full_name()
            )));
        }
        check_target(&folder)?;
        let input = ConnectRepositoryInput {
            account_id: repo.account_id,
            owner: repo.owner.clone(),
            name: repo.name.clone(),
            local_path: folder,
            clone_url: None,
            // What the owner chose for it before stays as it is.
            open_pull_requests: None,
            company_id: repo.company_id,
            project_id: repo.project_id,
        };
        let defaults = super::template::defaults_for_repository(&repo.owner, &repo.name);
        let done = self.clone_connected(&repo, &input, defaults).await?;
        self.record_change(
            actor,
            crate::change_audit::ChangeRecord::new("git.repository.download", "repository")
                .id(id)
                .details(serde_json::json!({ "repository": repo.full_name() })),
        )
        .await;
        if let Err(e) = self.start_waiting_for_repository().await {
            tracing::warn!(error = %e, "tasks waiting for a repository could not be started");
        }
        Ok(done)
    }

    async fn clone_connected(
        &self,
        repo: &ConnectedRepo,
        input: &ConnectRepositoryInput,
        defaults: Option<&'static aai_org::templates::americasm_dev::RepoDefaults>,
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
        // A template's work branch is checked out from the start (if the
        // remote has it; otherwise the default branch is).
        let mut branch = defaults.map(|d| d.work_branch.to_string());
        let clone = match self
            .git
            .cli()
            .clone_repo(
                &url,
                &input.local_path,
                &CloneOptions {
                    branch: branch.clone(),
                    depth: None,
                    auth: auth.clone(),
                },
            )
            .await
        {
            Ok(c) => c,
            Err(first) if branch.is_some() => {
                tracing::info!(error = %first, "the template's work branch could not be cloned; cloning the default branch");
                if input.local_path.exists()
                    && let Err(e) = std::fs::remove_dir_all(&input.local_path)
                {
                    return Err(CoreError::Internal(format!(
                        "a failed clone could not be cleaned up: {e}"
                    )));
                }
                branch = None;
                self.git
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
                    .await?
            }
            Err(e) => return Err(e.into()),
        };
        let checked_out = match branch {
            Some(b) => b,
            None => clone
                .current_branch()
                .await?
                .unwrap_or_else(|| repo.default_branch.clone()),
        };
        let mut saved = repo.clone();
        saved.local_path = Some(input.local_path.clone());
        self.git.update_repository(&saved).await?;
        Ok(ConnectedRepository {
            repository: self.git.get_repository(repo.id).await?,
            checked_out,
            template_defaults_applied: false,
            template_defaults_error: None,
            open_pull_requests_error: None,
        })
    }

    async fn finish_connect(
        &self,
        actor: &Actor,
        mut done: ConnectedRepository,
        open_pull_requests: Option<bool>,
    ) -> CoreResult<ConnectedRepository> {
        match self.apply_repo_defaults(actor, &done.repository).await {
            Ok(applied) => done.template_defaults_applied = applied,
            Err(e) => done.template_defaults_error = Some(e.to_string()),
        }
        if let Some(opens_itself) = open_pull_requests {
            let id = done.repository.id;
            match self
                .repo_set_finish_choice(actor, &id.to_string(), opens_itself)
                .await
            {
                Ok(_) => done.repository = self.git.get_repository(id).await?,
                Err(e) => done.open_pull_requests_error = Some(e.to_string()),
            }
        }
        Ok(done)
    }
}
