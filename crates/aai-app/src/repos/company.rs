//! Which company, and optionally which of its projects, a repository belongs
//! to. The record is `ConnectedRepo::company_id`; the database keeps it true
//! to the project and fills it in while there is only one company (migration
//! 0127). Everything that asks "whose is this?" reads that one field.

use crate::AppCore;
use crate::change_audit::ChangeRecord;
use aai_core::id::{CompanyId, ProjectId, TaskId};
use aai_core::{CoreError, CoreResult};
use aai_git::{ConnectedRepo, RepositoryId};
use aai_security::Actor;
use aai_storage::StorageError;
use aai_storage::sqlx::{self, Row};
use serde::Serialize;
use std::collections::BTreeMap;

/// Work of another company that keeps a repository where it is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RepositoryHold {
    pub task_id: TaskId,
    pub title: String,
}

/// What came of giving a repository to a company.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RepositoryAssignment {
    /// As it is now; unchanged while `held_by` names work.
    pub repository: ConnectedRepo,
    /// Unfinished work of another company in it. It has to end first, so
    /// nothing was changed.
    pub held_by: Vec<RepositoryHold>,
    /// Tasks that waited for a repository and started again.
    pub started: Vec<TaskId>,
}

/// What came of removing a repository from the app.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RepositoryForgotten {
    /// Unfinished work in it. It has to end first, so nothing was changed.
    pub held_by: Vec<RepositoryHold>,
}

impl AppCore {
    /// The project must be one of the company's.
    pub(super) async fn check_repository_home(
        &self,
        company: Option<CompanyId>,
        project: Option<ProjectId>,
    ) -> CoreResult<()> {
        if let Some(c) = company {
            self.org.get_company(c).await?;
        }
        if let Some(p) = project
            && Some(self.tasks.get_project(p).await?.company) != company
        {
            return Err(CoreError::Invalid(
                "choose a project of the company that works on this repository".into(),
            ));
        }
        Ok(())
    }

    /// Give a repository to a company and, optionally, one of its projects.
    /// Owner only; audited. Refused, naming the work, while another
    /// company's task is unfinished in it or still has a pull request open.
    /// Tasks that waited for a repository start again.
    pub async fn repository_assign(
        &self,
        actor: &Actor,
        id: RepositoryId,
        company: CompanyId,
        project: Option<ProjectId>,
    ) -> CoreResult<RepositoryAssignment> {
        self.require_repo_owner(actor).await?;
        self.check_repository_home(Some(company), project).await?;
        let repository = {
            // No work starts between the look and the change.
            let _no_starts = self.work.starts.write().await;
            let before = self.git.get_repository(id).await?;
            let held_by = self.repository_holds(&before, Some(company)).await?;
            if !held_by.is_empty() {
                return Ok(RepositoryAssignment {
                    repository: before,
                    held_by,
                    started: Vec::new(),
                });
            }
            let after = self.git.assign_repository(id, company, project).await?;
            self.record_change(
                actor,
                ChangeRecord::new("git.repository.assign", "repository")
                    .id(id)
                    .details(serde_json::json!({
                        "repository": after.full_name(),
                        "before": { "company": before.company_id, "project": before.project_id },
                        "after": { "company": after.company_id, "project": after.project_id },
                    })),
            )
            .await;
            after
        };
        Ok(RepositoryAssignment {
            repository,
            held_by: Vec::new(),
            started: self.start_waiting_for_repository().await?,
        })
    }

    /// Remove a repository from the app. Its folder, its branches and
    /// everything on its host stay as they are; only the app's own records of
    /// it go. Owner only; audited. Refused, naming the work, while a task is
    /// unfinished in it, and while one of its actions runs. An open pull
    /// request does not keep it: it lives on the host.
    pub async fn repository_forget(
        &self,
        actor: &Actor,
        id: RepositoryId,
    ) -> CoreResult<RepositoryForgotten> {
        self.require_repo_owner(actor).await?;
        // No work starts between the look and the change.
        let _no_starts = self.work.starts.write().await;
        let repo = self.git.get_repository(id).await?;
        let held_by = self.repository_holds(&repo, None).await?;
        if !held_by.is_empty() {
            return Ok(RepositoryForgotten { held_by });
        }
        let running: Option<String> = sqlx::query_scalar(
            "SELECT name FROM repo_action_runs
             WHERE repository_id = ? AND status = 'running' ORDER BY started_at LIMIT 1",
        )
        .bind(id.to_string())
        .fetch_optional(self.db.pool())
        .await
        .map_err(StorageError::from)?;
        if let Some(name) = running {
            return Err(CoreError::Conflict(format!(
                "\"{name}\" is still running in this repository; stop it first"
            )));
        }
        self.git.disconnect_repository(id).await?;
        self.record_change(
            actor,
            ChangeRecord::new("git.repository.forget", "repository")
                .id(id)
                .details(serde_json::json!({
                    "repository": repo.full_name(),
                    "company": repo.company_id,
                    "project": repo.project_id,
                    "folder_kept": repo.local_path,
                })),
        )
        .await;
        Ok(RepositoryForgotten { held_by })
    }

    /// Work that still uses `repo`: tasks being worked on now that may reach
    /// it, unfinished tasks with a work folder of it and, when it moves to
    /// the company `to`, pull requests that are still open. Work of `to`
    /// itself does not count.
    async fn repository_holds(
        &self,
        repo: &ConnectedRepo,
        to: Option<CompanyId>,
    ) -> CoreResult<Vec<RepositoryHold>> {
        let rows = sqlx::query(
            "SELECT t.id, t.title FROM tasks t
             WHERE (?1 IS NULL OR t.company_id <> ?1)
               AND ((t.status NOT IN ('completed', 'cancelled')
                     AND EXISTS (SELECT 1 FROM git_worktrees w
                                 WHERE w.task_id = t.id AND w.repository_id = ?2
                                   AND w.status = 'active'))
                 OR (?1 IS NOT NULL
                     AND EXISTS (SELECT 1 FROM git_trace g
                                 WHERE g.task_id = t.id AND g.repository_id = ?2
                                   AND g.pr_state = 'open')))
             ORDER BY t.created_at, t.id",
        )
        .bind(to.map(|c| c.to_string()))
        .bind(repo.id.to_string())
        .fetch_all(self.db.pool())
        .await
        .map_err(StorageError::from)?;
        let mut holds = BTreeMap::new();
        for r in &rows {
            let id: String = r.get("id");
            let task: TaskId = id
                .parse()
                .map_err(|_| CoreError::Storage(format!("task id {id:?}")))?;
            holds.insert(task, r.get::<String, _>("title"));
        }
        for w in self.work_running() {
            if Some(w.company_id) == to || Some(w.company_id) != repo.company_id {
                continue;
            }
            let project = self.tasks.get_task(w.task_id).await?.project;
            let reach = self
                .git
                .repositories_for_work(w.company_id, project)
                .await?;
            if reach.iter().any(|r| r.id == repo.id) {
                holds.insert(w.task_id, w.task_title);
            }
        }
        Ok(holds
            .into_iter()
            .map(|(task_id, title)| RepositoryHold { task_id, title })
            .collect())
    }
}
