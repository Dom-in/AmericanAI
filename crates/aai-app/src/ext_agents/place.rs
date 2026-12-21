//! Where an outside agent works on a task: in the task's repository, or in a
//! folder of the app's own when there is none ([`super::own_folder`]). A
//! repository is never needed. When several could be meant, or the one that
//! is meant was not downloaded, the owner chooses on the task.

use super::own_folder::{FolderState, TaskFolder};
use crate::AppCore;
use aai_core::id::TaskId;
use aai_core::{CoreError, CoreResult};
use aai_extagent::{OwnFolder, Worktree};
use aai_git::pr::TemplateVars;
use aai_git::worktree::{NewWorktree, WorktreeStatus};
use aai_git::{ConnectedRepo, GitCli, ManagedWorktree, RepositoryId};
use aai_runtime::{AgentStatus, Run, StopCause};
use aai_security::{Action, Actor, Resource};
use aai_tasks::{Task, TaskFilter, TaskStatus};
use aai_workforce::{CompanyGit, ExternalOutcome};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::path::PathBuf;

/// What the owner chose for a task.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "kind")]
pub enum PlaceChoice {
    /// Work without a repository.
    OwnFolder,
    Repository {
        repository_id: RepositoryId,
    },
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(super) struct PlaceRecord {
    pub choice: Option<PlaceChoice>,
    pub folder: Option<TaskFolder>,
}

pub(super) fn place_key(task: TaskId) -> String {
    format!("ext_agent.place.{task}")
}

/// A repository the owner can choose for the task.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PlaceRepo {
    pub repository_id: RepositoryId,
    pub name: String,
    pub downloaded: bool,
}

/// What the task's page shows about where it works.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TaskWorkPlace {
    /// The task waits for the owner to choose one of `repositories`, or to
    /// work without one.
    pub choose: bool,
    pub repositories: Vec<PlaceRepo>,
    /// The task waits for git to be installed.
    pub git_missing: bool,
    /// The app's own folder with the task's files, once it worked in one.
    pub folder: Option<TaskFolder>,
}

enum Decision {
    Own,
    Repository(Box<ConnectedRepo>),
    Ask(StopCause),
}

/// Where a run works, ready for the launch.
pub(super) struct WorkPlace {
    pub worktree: ManagedWorktree,
    repository: Option<RepositoryId>,
    pub own: Option<OwnFolder>,
    root: PathBuf,
}

impl WorkPlace {
    /// `false`: the task has no repository, so nothing is ever pushed or
    /// proposed as a pull request.
    pub(super) fn publishes(&self) -> bool {
        self.repository.is_some()
    }

    pub(super) fn open(&self) -> CoreResult<Worktree> {
        Ok(Worktree::open(&self.worktree.path, &self.root)?)
    }

    /// What the launch gate knows the place by.
    pub(super) fn repository_ref(&self) -> String {
        self.repository
            .map_or_else(|| "own-folder".into(), |id| id.to_string())
    }

    /// What the agent is told about the place.
    pub(super) fn briefing(&self) -> &'static str {
        if self.publishes() {
            ""
        } else {
            "\n\nThis task has no repository. Work in the current folder and save every result \
             there as a file, so the owner can open it. There is nothing to push and no pull \
             request to open."
        }
    }

    /// The line about the changes under the agent's report.
    pub(super) fn changes_note(&self, files: usize) -> String {
        if self.publishes() {
            format!(
                "Worktree {} (branch {}): {files} changed file(s), uncommitted.",
                self.worktree.path.display(),
                self.worktree.branch
            )
        } else {
            format!("{files} changed file(s) in the task's folder.")
        }
    }
}

/// The run stopped because its task had no place to work in. Runs recorded
/// before the cause had a name are known by their reason.
fn waited_for_place(run: &Run) -> bool {
    if run.status != AgentStatus::Blocked {
        return false;
    }
    match run.state.stop_cause {
        Some(
            StopCause::RepositoryCompany
            | StopCause::ChooseRepository
            | StopCause::DownloadRepository
            | StopCause::GitMissing,
        ) => true,
        Some(StopCause::LaunchRefused) => run.state.status_reason.as_deref().is_some_and(|r| {
            r.starts_with("no connected repository with a local clone belongs to")
                || r.ends_with("put the task in a project with one repository")
                || r == "the repository has no local clone"
        }),
        _ => false,
    }
}

impl AppCore {
    async fn place_record(&self, task: TaskId) -> CoreResult<PlaceRecord> {
        let saved = self.db.settings().get(&place_key(task)).await?;
        Ok(saved.unwrap_or_default())
    }

    /// The owner's choice, else the one repository of the project or company
    /// ([`aai_git::GitService::repositories_for_work`]), else the app's own
    /// folder. Anything else is the owner's to settle.
    async fn decide_place(&self, task: &Task) -> CoreResult<Decision> {
        let mut repos = self
            .git
            .repositories_for_work(task.company, task.project)
            .await?;
        match self.place_record(task.id).await?.choice {
            Some(PlaceChoice::OwnFolder) => return Ok(Decision::Own),
            Some(PlaceChoice::Repository { repository_id })
                if repos.iter().any(|r| r.id == repository_id) =>
            {
                repos.retain(|r| r.id == repository_id)
            }
            // The chosen one is no longer the company's: decide again.
            _ => {}
        }
        if repos.is_empty() {
            let all = self.git.list_repositories().await?;
            return Ok(if all.iter().any(|r| r.company_id.is_none()) {
                Decision::Ask(StopCause::RepositoryCompany)
            } else {
                Decision::Own
            });
        }
        repos.retain(|r| r.local_path.is_some());
        Ok(match repos.len() {
            0 => Decision::Ask(StopCause::DownloadRepository),
            1 => Decision::Repository(Box::new(repos.remove(0))),
            _ => Decision::Ask(StopCause::ChooseRepository),
        })
    }

    /// The folder `run` works in, made if needed; or how the run ends when
    /// the owner has to settle something first.
    pub(super) async fn work_place(
        &self,
        task: &Task,
        run: &Run,
    ) -> CoreResult<Result<WorkPlace, ExternalOutcome>> {
        let no_place = |reason: &str, cause| {
            Ok(Err(ExternalOutcome::NoWorkPlace {
                reason: reason.into(),
                cause,
            }))
        };
        // Every kind of work folder needs it; nothing is made before it is there.
        if let Err(e) = self.git.cli().clone().version().await {
            tracing::warn!(error = %e, "git could not be started for an agent app's work folder");
            return no_place(
                "git is not installed on this computer",
                StopCause::GitMissing,
            );
        }
        let company_git = CompanyGit::new(
            self.db.clone(),
            self.git.clone(),
            self.git.cli().clone(),
            self.workspaces_dir(),
        );
        let root = company_git.worktree_root(task.company)?;
        match self.decide_place(task).await? {
            Decision::Own => {
                let (worktree, own) = self.own_worktree(task, run).await?;
                Ok(Ok(WorkPlace {
                    worktree,
                    repository: None,
                    own: Some(own),
                    root,
                }))
            }
            Decision::Repository(repo) => Ok(Ok(WorkPlace {
                worktree: worktree_for(&company_git, task, run, &repo).await?,
                repository: Some(repo.id),
                own: None,
                root,
            })),
            Decision::Ask(cause) => no_place(
                match cause {
                    StopCause::RepositoryCompany => {
                        "a repository is connected, but no company was chosen for it yet"
                    }
                    StopCause::DownloadRepository => {
                        "the repository was not downloaded to this computer"
                    }
                    _ => "several repositories could hold this work",
                },
                cause,
            ),
        }
    }

    /// Where the task works, and what the owner can choose. Needs
    /// `task.view`.
    pub async fn task_work_place(&self, actor: &Actor, id: TaskId) -> CoreResult<TaskWorkPlace> {
        self.require_task_view(actor, id).await?;
        let task = self.tasks.get_task(id).await?;
        let runs = self.engine.store().list_for_task(id).await?;
        let waits = (task.status == TaskStatus::Blocked && !self.is_task_running(id))
            .then(|| runs.last().filter(|r| waited_for_place(r)))
            .flatten();
        let git_missing = waits.is_some_and(|r| r.state.stop_cause == Some(StopCause::GitMissing));
        let choose = waits.is_some()
            && !git_missing
            && matches!(self.decide_place(&task).await?, Decision::Ask(_));
        let repositories = if choose {
            self.git
                .repositories_for_work(task.company, task.project)
                .await?
                .into_iter()
                .map(|r| PlaceRepo {
                    repository_id: r.id,
                    name: r.full_name(),
                    downloaded: r.local_path.is_some(),
                })
                .collect()
        } else {
            Vec::new()
        };
        Ok(TaskWorkPlace {
            choose,
            repositories,
            git_missing,
            folder: self.place_record(id).await?.folder,
        })
    }

    /// Choose where the task works, then let it go on. Needs a person with
    /// `task.update`; audited. Refused while it is being worked on.
    pub async fn task_work_place_choose(
        &self,
        actor: &Actor,
        id: TaskId,
        choice: PlaceChoice,
    ) -> CoreResult<()> {
        if !matches!(actor, Actor::Human(_)) {
            return Err(CoreError::PermissionDenied(
                "a signed-in person chooses where a task works".into(),
            ));
        }
        let task = self.tasks.get_task(id).await?;
        self.security
            .require_and_record(
                actor,
                Action::TaskUpdate,
                &Resource::Task {
                    company: task.company,
                    task: Some(id),
                },
                json!({ "work_place": choice }),
            )
            .await?;
        if self.is_task_running(id) {
            return Err(CoreError::Conflict(
                "the task is being worked on; stop it first".into(),
            ));
        }
        if let PlaceChoice::Repository { repository_id } = choice {
            let repos = self
                .git
                .repositories_for_work(task.company, task.project)
                .await?;
            if !repos.iter().any(|r| r.id == repository_id) {
                return Err(CoreError::Invalid(
                    "this repository belongs to another company or project".into(),
                ));
            }
        }
        let place = PlaceRecord {
            choice: Some(choice),
            ..self.place_record(id).await?
        };
        self.db.settings().set(&place_key(id), &place).await?;
        self.start_task_work(id).await?;
        Ok(())
    }

    /// The task's folder, to open it. Accepted files that could not be kept
    /// at the time are put in place first. Needs `task.view`.
    pub async fn task_folder(&self, actor: &Actor, id: TaskId) -> CoreResult<PathBuf> {
        self.require_task_view(actor, id).await?;
        let task = self.tasks.get_task(id).await?;
        let folder = self.place_record(id).await?.folder;
        if task.status == TaskStatus::Completed
            && folder.is_some_and(|f| f.state == FolderState::Task)
        {
            self.keep_after_acceptance(&task).await;
        }
        self.place_record(id)
            .await?
            .folder
            .map(|f| f.path)
            .filter(|p| p.is_dir())
            .ok_or_else(|| CoreError::not_found("folder of task", id.to_string()))
    }

    /// Start again every task that stopped for want of a place to work and
    /// has one now. Each goes through [`AppCore::start_task_work`] with all
    /// its checks; one that cannot start yet is tried again on the next pass.
    pub async fn start_waiting_for_repository(&self) -> CoreResult<Vec<TaskId>> {
        let mut started = Vec::new();
        let filter = TaskFilter::default().with_status(TaskStatus::Blocked);
        for task in self.tasks.list_tasks(&filter).await? {
            let runs = self.engine.store().list_for_task(task.id).await?;
            let Some(run) = runs.last().filter(|r| waited_for_place(r)) else {
                continue;
            };
            if self.is_task_running(task.id)
                || matches!(self.decide_place(&task).await?, Decision::Ask(_))
                || (run.state.stop_cause == Some(StopCause::GitMissing)
                    && self.git.cli().clone().version().await.is_err())
            {
                continue;
            }
            match self.start_task_work(task.id).await {
                Ok(_) => started.push(task.id),
                Err(e) => {
                    tracing::info!(task = %task.id, error = %e, "a task has a place to work now but cannot start yet")
                }
            }
        }
        Ok(started)
    }
}

/// The task's own worktree, or a new one from the repository's default branch.
async fn worktree_for(
    company_git: &CompanyGit,
    task: &Task,
    run: &Run,
    repo: &ConnectedRepo,
) -> CoreResult<ManagedWorktree> {
    let root = repo
        .local_path
        .clone()
        .ok_or_else(|| CoreError::Internal(format!("{} has no local clone", repo.full_name())))?;
    let manager = company_git.worktrees(task.company)?;
    if let Some(w) = manager
        .list(&root)
        .await?
        .into_iter()
        .find(|w| w.task_id == Some(task.id) && w.status == WorktreeStatus::Active)
    {
        return Ok(w);
    }
    Ok(manager
        .create(NewWorktree {
            repo_root: root,
            repository_id: Some(repo.id),
            base_ref: repo.default_branch.clone(),
            vars: TemplateVars {
                task_id: Some(task.id),
                title: task.title.clone(),
                employee: run.state.identity.name.clone(),
                employee_id: Some(run.employee_id),
                issue_number: None,
                summary: String::new(),
            },
            branch: None,
        })
        .await?)
}
