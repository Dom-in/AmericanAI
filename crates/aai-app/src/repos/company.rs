//! Which company, and optionally which of its projects, a repository belongs
//! to. The record is `ConnectedRepo::company_id`; the database keeps it true
//! to the project and fills it in while there is only one company (migration
//! 0127). Everything that asks "whose is this?" reads that one field.

use crate::AppCore;
use crate::change_audit::ChangeRecord;
use aai_core::id::{CompanyId, ProjectId, TaskId};
use aai_core::{CoreError, CoreResult};
use aai_git::{ConnectedRepo, RepositoryId};
use aai_runtime::{AgentStatus, Run, StopCause};
use aai_security::Actor;
use aai_storage::StorageError;
use aai_storage::sqlx::{self, Row};
use aai_tasks::{Task, TaskFilter, TaskStatus};
use aai_workforce::ExternalOutcome;
use serde::Serialize;
use std::collections::BTreeMap;

const NO_CLONE: &str = "no connected repository with a local clone belongs to this task's project or company; connect one before an external agent can work on it";
const SEVERAL: &str =
    "repositories could hold this work; put the task in a project with one repository";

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
            let held_by = self.repository_holds(&before, company).await?;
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

    /// Work of companies other than `company` that still uses `repo`: tasks
    /// being worked on now that may reach it, unfinished tasks with a work
    /// folder of it, and pull requests that are still open.
    async fn repository_holds(
        &self,
        repo: &ConnectedRepo,
        company: CompanyId,
    ) -> CoreResult<Vec<RepositoryHold>> {
        let rows = sqlx::query(
            "SELECT t.id, t.title FROM tasks t
             WHERE t.company_id <> ?1
               AND ((t.status NOT IN ('completed', 'cancelled')
                     AND EXISTS (SELECT 1 FROM git_worktrees w
                                 WHERE w.task_id = t.id AND w.repository_id = ?2
                                   AND w.status = 'active'))
                 OR EXISTS (SELECT 1 FROM git_trace g
                            WHERE g.task_id = t.id AND g.repository_id = ?2
                              AND g.pr_state = 'open'))
             ORDER BY t.created_at, t.id",
        )
        .bind(company.to_string())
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
            if w.company_id == company || Some(w.company_id) != repo.company_id {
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

    /// The repository an external agent works in for `task`, or how its run
    /// ends without one: the one with a local clone among
    /// [`aai_git::GitService::repositories_for_work`].
    pub(crate) async fn task_repo(
        &self,
        task: &Task,
    ) -> CoreResult<Result<ConnectedRepo, ExternalOutcome>> {
        let of_company = self
            .git
            .repositories_for_work(task.company, task.project)
            .await?;
        let none_of_company = of_company.is_empty();
        let mut repos: Vec<_> = of_company
            .into_iter()
            .filter(|r| r.local_path.is_some())
            .collect();
        Ok(match repos.len() {
            1 => Ok(repos.remove(0)),
            0 if none_of_company && self.repositories_without_company().await? => {
                Err(ExternalOutcome::NoWorkPlace {
                    reason: "a repository is connected, but no company was chosen for it yet"
                        .into(),
                    cause: StopCause::RepositoryCompany,
                })
            }
            0 => Err(ExternalOutcome::Denied {
                reason: NO_CLONE.into(),
            }),
            n => Err(ExternalOutcome::Denied {
                reason: format!("{n} {SEVERAL}"),
            }),
        })
    }

    async fn repositories_without_company(&self) -> CoreResult<bool> {
        let repos = self.git.list_repositories().await?;
        Ok(repos.iter().any(|r| r.company_id.is_none()))
    }

    /// Start again every task that stopped for want of a repository and has
    /// one now. Each goes through [`AppCore::start_task_work`] with all its
    /// checks; one that cannot start yet is tried again on the next pass.
    pub async fn start_waiting_for_repository(&self) -> CoreResult<Vec<TaskId>> {
        let mut started = Vec::new();
        let filter = TaskFilter::default().with_status(TaskStatus::Blocked);
        for task in self.tasks.list_tasks(&filter).await? {
            let runs = self.engine.store().list_for_task(task.id).await?;
            let waits = runs
                .iter()
                .max_by_key(|r| r.created_at)
                .is_some_and(waited_for_repository);
            if !waits || self.is_task_running(task.id) || self.task_repo(&task).await?.is_err() {
                continue;
            }
            match self.start_task_work(task.id).await {
                Ok(_) => started.push(task.id),
                Err(e) => {
                    tracing::info!(task = %task.id, error = %e, "a task has its repository now but cannot start yet")
                }
            }
        }
        Ok(started)
    }
}

/// The run stopped because its task had no one repository to work in. Runs
/// recorded before the cause had a name are known by their reason.
fn waited_for_repository(run: &Run) -> bool {
    if run.status != AgentStatus::Blocked {
        return false;
    }
    match run.state.stop_cause {
        Some(StopCause::RepositoryCompany) => true,
        Some(StopCause::LaunchRefused) => run
            .state
            .status_reason
            .as_deref()
            .is_some_and(|r| r == NO_CLONE || r.ends_with(SEVERAL)),
        _ => false,
    }
}
