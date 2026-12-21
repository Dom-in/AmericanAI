//! What happens with finished work, per repository: a pull request is
//! prepared for a person to open, or AmericanAI opens it by itself.
//!
//! "By itself" is the owner's standing permission for exactly two things:
//! pushing a task's own branch and opening its pull request into the work
//! branch. Only a signed-in person with the right to approve high-risk work
//! can give it, no tool leads here, and it is read again before every step
//! that reaches the host. Merging is never part of it.

use super::parse_repo;
use crate::AppCore;
use crate::change_audit::ChangeRecord;
use aai_core::id::CompanyId;
use aai_core::{CoreError, CoreResult};
use aai_git::{ConnectedRepo, PrMode, RepositoryId};
use aai_reposync::{RemoteMode, RepoSyncSettings, SettingsReader};
use aai_security::{Action, Actor, GrantPolicy, Resource};
use aai_storage::sqlx::{self, Row};
use aai_storage::{Db, StorageError, parse_ts, ts};
use chrono::{DateTime, Utc};
use serde::Serialize;
use serde_json::json;

const OPENS_ITSELF: &str = "auto_pr";
const PREPARES: &str = "manual";

/// The owner's choice for one repository, as the screens show it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RepoFinishChoice {
    pub repository_id: RepositoryId,
    pub repository: String,
    /// AmericanAI opens the pull request by itself.
    pub opens_itself: bool,
    /// False until a person chose; then pull requests are only prepared.
    pub chosen: bool,
    pub chosen_at: Option<DateTime<Utc>>,
    /// "Employees may work here".
    pub selected: bool,
    /// Connected with an account: without one there are no pull requests.
    pub has_account: bool,
    /// The branch pull requests go into.
    pub work_branch: String,
}

/// The standing permission as it is now, for whoever has to ask: built
/// before the [`AppCore`], because the gatekeeper asks too.
#[derive(Clone)]
pub(crate) struct FinishPermission {
    db: Db,
    pub(crate) settings: SettingsReader,
    grants: GrantPolicy,
}

impl FinishPermission {
    pub(crate) fn new(db: Db, grants: GrantPolicy) -> Self {
        Self {
            settings: SettingsReader::new(&db),
            db,
            grants,
        }
    }

    /// Whether it covers a repository now, for work of `company`.
    pub(crate) async fn covers(&self, id: RepositoryId, company: CompanyId) -> CoreResult<bool> {
        Ok(self
            .settings
            .get(id)
            .await
            .map_err(super::sync_err)?
            .selected_for_agents
            && self.row(id).await?.is_some_and(|(auto, _)| auto)
            && !self.grants.forbids_standing(company).await?)
    }

    /// The settings of a repository where the engine's own employees push
    /// their task's branch and open its pull request without asking; `None`
    /// where they ask.
    pub(crate) async fn for_engine(
        &self,
        repo: &ConnectedRepo,
        company: CompanyId,
    ) -> CoreResult<Option<RepoSyncSettings>> {
        if repo.pr_mode != PrMode::AutoPr || !self.covers(repo.id, company).await? {
            return Ok(None);
        }
        let settings = self.settings.get(repo.id).await.map_err(super::sync_err)?;
        // The tools open pull requests in the connected repository; a fork's
        // belong in the original one.
        Ok((settings.mode == RemoteMode::Direct).then_some(settings))
    }

    async fn row(&self, id: RepositoryId) -> CoreResult<Option<(bool, DateTime<Utc>)>> {
        let row =
            sqlx::query("SELECT mode, chosen_at FROM git_finish_choices WHERE repository_id=?")
                .bind(id.to_string())
                .fetch_optional(self.db.pool())
                .await
                .map_err(StorageError::from)?;
        row.map(|r| {
            Ok((
                r.get::<String, _>("mode") == OPENS_ITSELF,
                parse_ts(&r.get::<String, _>("chosen_at"))?,
            ))
        })
        .transpose()
    }
}

impl AppCore {
    pub(crate) fn finish_permission(&self) -> FinishPermission {
        FinishPermission::new(self.db.clone(), self.grants.clone())
    }

    async fn finish_choice_row(
        &self,
        id: RepositoryId,
    ) -> CoreResult<Option<(bool, DateTime<Utc>)>> {
        self.finish_permission().row(id).await
    }

    pub(super) async fn finish_choice_of(
        &self,
        repo: &ConnectedRepo,
    ) -> CoreResult<RepoFinishChoice> {
        let settings = self
            .repos
            .sync
            .settings(repo.id)
            .await
            .map_err(super::sync_err)?;
        let row = self.finish_choice_row(repo.id).await?;
        Ok(RepoFinishChoice {
            repository_id: repo.id,
            repository: repo.full_name(),
            opens_itself: row.is_some_and(|(auto, _)| auto),
            chosen: row.is_some(),
            chosen_at: row.map(|(_, at)| at),
            selected: settings.selected_for_agents,
            has_account: repo.account_id.is_some(),
            work_branch: settings.effective_work_branch(repo),
        })
    }

    /// The choice of every repository `actor` may see.
    pub async fn repo_finish_choices(&self, actor: &Actor) -> CoreResult<Vec<RepoFinishChoice>> {
        let mut out = Vec::new();
        for r in self.repo_sync_list_for(actor).await? {
            let repo = self.git.get_repository(r.repository_id).await?;
            out.push(self.finish_choice_of(&repo).await?);
        }
        Ok(out)
    }

    /// Give (or take back) the standing permission. Taking it back needs
    /// only the right to change repository settings.
    pub async fn repo_set_finish_choice(
        &self,
        actor: &Actor,
        repo: &str,
        opens_itself: bool,
    ) -> CoreResult<RepoFinishChoice> {
        self.require_repo_owner(actor).await?;
        let mut repo = self.git.get_repository(parse_repo(repo)?).await?;
        let company = repo.company_id;
        if opens_itself {
            if repo.account_id.is_none() {
                return Err(CoreError::Invalid(format!(
                    "{} is connected without a GitHub account, so pull requests cannot be opened for it",
                    repo.full_name()
                )));
            }
            if self.standing_permissions_off(company).await? {
                return Err(CoreError::PermissionDenied(
                    "this company does not allow permissions that last; allow them in its settings first".into(),
                ));
            }
            self.security
                .require_and_record(
                    actor,
                    Action::ApproveHigh,
                    &Resource::Approval {
                        company,
                        id: Some(repo.id.to_string()),
                    },
                    json!({
                        "standing_permission": "open_pull_requests",
                        "repository": repo.full_name(),
                        "allows": ["push the task's own branch", "open its pull request into the work branch"],
                    }),
                )
                .await?;
        }
        let by = actor
            .human()
            .map(|h| h.user_id().to_string())
            .ok_or_else(|| CoreError::PermissionDenied("a signed-in person chooses this".into()))?;
        let before = self.finish_choice_row(repo.id).await?.map(|(auto, _)| auto);
        sqlx::query(
            "INSERT INTO git_finish_choices (repository_id, mode, chosen_by, chosen_at) VALUES (?,?,?,?)
             ON CONFLICT (repository_id) DO UPDATE SET mode=excluded.mode,
               chosen_by=excluded.chosen_by, chosen_at=excluded.chosen_at",
        )
        .bind(repo.id.to_string())
        .bind(if opens_itself { OPENS_ITSELF } else { PREPARES })
        .bind(by)
        .bind(ts(aai_core::now()))
        .execute(self.db.pool())
        .await
        .map_err(StorageError::from)?;
        // What the engine's own employees get when their call is approved.
        repo.pr_mode = if opens_itself {
            PrMode::AutoPr
        } else {
            PrMode::Manual
        };
        self.git.update_repository(&repo).await?;
        let mut record = ChangeRecord::new("git.repository.finished_work.set", "repository")
            .id(repo.id)
            .details(json!({
                "repository": repo.full_name(),
                "opens_pull_requests_itself": opens_itself,
                "before": before,
            }));
        if let Some(c) = company {
            record = record.company(c);
        }
        self.record_change(actor, record).await;
        self.finish_choice_of(&repo).await
    }

    async fn standing_permissions_off(&self, company: Option<CompanyId>) -> CoreResult<bool> {
        Ok(match company {
            Some(c) => self.grants.forbids_standing(c).await?,
            None => false,
        })
    }

    /// Whether the owner's standing permission covers a repository now, for
    /// work of `company`.
    pub(crate) async fn may_open_by_itself(
        &self,
        id: RepositoryId,
        company: CompanyId,
    ) -> CoreResult<bool> {
        self.finish_permission().covers(id, company).await
    }

    /// Forbid (or allow again) permissions that last in a company. Like its
    /// grants, the permission to open pull requests by itself is then taken
    /// back, and does not return when they are allowed again.
    pub async fn forbid_standing_permissions(
        &self,
        actor: &Actor,
        company: CompanyId,
        forbid: bool,
        reason: &str,
    ) -> CoreResult<Vec<aai_security::grants::GrantId>> {
        let revoked = self
            .grants
            .set_forbid_standing(actor, company, forbid, reason)
            .await?;
        if forbid {
            for repo in self.git.list_repositories().await? {
                let on = self
                    .finish_choice_row(repo.id)
                    .await?
                    .is_some_and(|(auto, _)| auto);
                if on && repo.company_id == Some(company) {
                    self.repo_set_finish_choice(actor, &repo.id.to_string(), false)
                        .await?;
                }
            }
        }
        Ok(revoked)
    }
}
