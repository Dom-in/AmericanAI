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
use aai_git::{ConnectedRepo, ManagedWorktree, RepositoryId, WorktreeManager};
use aai_reposync::BranchVars;
use aai_runtime::{AgentStatus, Run, StopCause};
use aai_security::{Action, Actor, Resource};
use aai_tasks::{Task, TaskFilter, TaskStatus};
use aai_workforce::{CompanyGit, ExternalOutcome};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::path::{Path, PathBuf};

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
    /// The owner has not let employees work in it: that comes first.
    pub closed: bool,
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
    /// The task waits for the owner to trust its repository.
    pub trust: Option<TrustAsk>,
    /// A backup carries the task on while its agent app is at its limit.
    pub handover: Option<super::HandoverView>,
}

/// The repository a task's AI app waits to be trusted for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TrustAsk {
    pub company_id: aai_core::id::CompanyId,
    pub repository_id: RepositoryId,
    pub repository: String,
    /// The AI app's name, as the owner knows it.
    pub app: String,
}

enum Decision {
    Own,
    Repository(Box<ConnectedRepo>),
    Ask(StopCause),
}

/// Where a run works, ready for the launch.
pub(super) struct WorkPlace {
    pub worktree: ManagedWorktree,
    /// `None`: the task has no repository, so nothing is ever pushed or
    /// proposed as a pull request.
    pub repository: Option<Box<ConnectedRepo>>,
    pub own: Option<OwnFolder>,
    root: PathBuf,
}

impl WorkPlace {
    fn publishes(&self) -> bool {
        self.repository.is_some()
    }

    pub(super) fn open(&self) -> CoreResult<Worktree> {
        Ok(Worktree::open(&self.worktree.path, &self.root)?)
    }

    /// What the launch gate knows the place by.
    pub(super) fn repository_ref(&self) -> String {
        self.repository
            .as_ref()
            .map_or_else(|| "own-folder".into(), |r| r.id.to_string())
    }

    /// What the agent is told about the place.
    pub(super) fn briefing(&self) -> &'static str {
        if self.publishes() {
            ""
        } else {
            "This task has no repository. Work in the current folder and save every result \
             there as a file, so the owner can open it. There is nothing to push and no pull \
             request to open."
        }
    }

    /// The line about the changes under the agent's report. `published`:
    /// what became of them as a pull request.
    pub(super) fn changes_note(&self, files: usize, published: Option<&str>) -> String {
        if self.publishes() {
            format!(
                "Worktree {} (branch {}): {files} changed file(s){}",
                self.worktree.path.display(),
                self.worktree.branch,
                match published {
                    Some(said) => format!(". {said}"),
                    None => ", uncommitted.".to_string(),
                }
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
            | StopCause::RepositoryClosed
            | StopCause::RepositoryNotTrusted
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

    /// The repository the owner chose for a task, if any.
    pub(crate) async fn place_repository(&self, task: TaskId) -> CoreResult<Option<RepositoryId>> {
        Ok(match self.place_record(task).await?.choice {
            Some(PlaceChoice::Repository { repository_id }) => Some(repository_id),
            _ => None,
        })
    }

    /// The owner's choice, else the one repository of the project or company
    /// ([`aai_git::GitService::repositories_for_work`]), else the app's own
    /// folder. Anything else is the owner's to settle.
    async fn decide_place(&self, task: &Task) -> CoreResult<Decision> {
        let mut repos = self
            .git
            .repositories_for_work(task.company, task.project)
            .await?;
        let record = self.place_record(task.id).await?;
        match record.choice {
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
        let mut repos = self.git.prefer_open(repos).await?;
        repos.retain(|r| r.local_path.is_some());
        Ok(match repos.len() {
            0 => Decision::Ask(StopCause::DownloadRepository),
            1 if !self.git.open_to_employees(&repos[0]).await? => {
                // Its files are in the app's own folder already.
                if record.choice.is_none() && record.folder.is_some() {
                    Decision::Own
                } else {
                    Decision::Ask(StopCause::RepositoryClosed)
                }
            }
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
        if let Err(e) = self.git.cli().version().await {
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
            Decision::Repository(repo) => Ok(
                match worktree_for(self, &company_git, task, run, &repo).await? {
                    Ok(worktree) => Ok(WorkPlace {
                        worktree,
                        repository: Some(repo),
                        own: None,
                        root,
                    }),
                    Err(reason) => Err(ExternalOutcome::Denied { reason }),
                },
            ),
            Decision::Ask(cause) => no_place(
                match cause {
                    StopCause::RepositoryCompany => {
                        "a repository is connected, but no company was chosen for it yet"
                    }
                    StopCause::DownloadRepository => {
                        "the repository was not downloaded to this computer"
                    }
                    StopCause::RepositoryClosed => {
                        "the owner has not let employees work in this repository yet"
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
        let trust = match waits {
            Some(r) if r.state.stop_cause == Some(StopCause::RepositoryNotTrusted) => {
                self.trust_ask(&task, r).await?
            }
            _ => None,
        };
        let choose = waits.is_some()
            && !git_missing
            && trust.is_none()
            && matches!(self.decide_place(&task).await?, Decision::Ask(_));
        let mut repositories = Vec::new();
        if choose {
            let repos = self
                .git
                .repositories_for_work(task.company, task.project)
                .await?;
            for r in repos {
                repositories.push(PlaceRepo {
                    repository_id: r.id,
                    name: r.full_name(),
                    downloaded: r.local_path.is_some(),
                    closed: !self.git.open_to_employees(&r).await?,
                });
            }
        }
        Ok(TaskWorkPlace {
            choose,
            repositories,
            git_missing,
            folder: self.place_record(id).await?.folder,
            trust,
            handover: self.task_handover(id).await,
        })
    }

    /// What the owner is asked to trust, while it is still not trusted.
    async fn trust_ask(&self, task: &Task, run: &Run) -> CoreResult<Option<TrustAsk>> {
        let Decision::Repository(repo) = self.decide_place(task).await? else {
            return Ok(None);
        };
        if self.repository_trusted(task.company, repo.id).await? {
            return Ok(None);
        }
        let app = match self
            .ext_agent_spec(
                &super::staffing::staffed_on(&self.db, run.employee_id)
                    .await?
                    .unwrap_or_default(),
            )
            .await
        {
            Ok((spec, _, _)) => spec.display_name,
            Err(_) => return Ok(None),
        };
        Ok(Some(TrustAsk {
            company_id: task.company,
            repository_id: repo.id,
            repository: repo.full_name(),
            app,
        }))
    }

    async fn repository_trusted(
        &self,
        company: aai_core::id::CompanyId,
        repo: RepositoryId,
    ) -> CoreResult<bool> {
        let key = super::gate::repo_trusted_key(company, &repo.to_string());
        Ok(self.db.settings().get::<bool>(&key).await?.unwrap_or(false))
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
        match task.assignee {
            // Never started: it has to become ready first.
            Some(a) if matches!(task.status, TaskStatus::Backlog | TaskStatus::Planned) => {
                self.assign_and_start(id, a).await?
            }
            _ => self.start_task_work(id).await?,
        };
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
                    && self.git.cli().version().await.is_err())
                || (run.state.stop_cause == Some(StopCause::RepositoryNotTrusted)
                    && self.trust_ask(&task, run).await?.is_some())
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

/// The task's own worktree, or a new one from the branch the owner chose to
/// work on, as the host has it now. `Err` says why there can be none.
async fn worktree_for(
    core: &AppCore,
    company_git: &CompanyGit,
    task: &Task,
    run: &Run,
    repo: &ConnectedRepo,
) -> CoreResult<Result<ManagedWorktree, String>> {
    let root = repo
        .local_path
        .as_deref()
        .ok_or_else(|| CoreError::Internal(format!("{} has no local clone", repo.full_name())))?;
    let manager = company_git.worktrees(task.company)?;
    if let Some(w) = manager
        .list(root)
        .await?
        .into_iter()
        .find(|w| w.task_id == Some(task.id) && w.status == WorktreeStatus::Active)
    {
        return Ok(Ok(w));
    }
    let settings = core
        .repos
        .sync
        .settings(repo.id)
        .await
        .map_err(crate::repos::sync_err)?;
    if !settings.allow_new_branches {
        return Ok(Err(format!(
            "employees may not make new branches in {}; allow it in the repository's settings",
            repo.full_name()
        )));
    }
    let branch = core
        .repos
        .sync
        .new_branch_name(
            repo.id,
            &BranchVars {
                employee: run.state.identity.name.clone(),
                task_id: task.id,
                task_title: aai_security::redact(&task.title),
            },
        )
        .await
        .map_err(crate::repos::sync_err)?;
    let base = settings.effective_work_branch(repo);
    start_from_host(core, &manager, repo, root, &base).await?;
    Ok(Ok(manager
        .create(NewWorktree {
            repo_root: root.to_path_buf(),
            repository_id: Some(repo.id),
            base_ref: base,
            vars: TemplateVars {
                task_id: Some(task.id),
                title: aai_security::redact(&task.title),
                employee: run.state.identity.name.clone(),
                employee_id: Some(run.employee_id),
                issue_number: None,
                summary: String::new(),
            },
            branch: Some(branch),
        })
        .await?))
}

/// Read where the work branch is from its host (the original repository for
/// a fork), so new work starts from today's code. When the host does not
/// answer, the start point read before is used if there is one.
async fn start_from_host(
    core: &AppCore,
    manager: &WorktreeManager,
    repo: &ConnectedRepo,
    root: &Path,
    branch: &str,
) -> CoreResult<()> {
    let read = async {
        let target = core.publish_target(repo).await?;
        let Some((url, auth)) = core.git.base_address(repo, &target).await? else {
            return Ok(());
        };
        manager
            .refresh_start_point(root, repo.id, branch, Some((&url, auth.as_ref())))
            .await?;
        Ok::<_, CoreError>(())
    }
    .await;
    match read {
        Ok(()) => Ok(()),
        Err(e) if manager.start_point(repo.id, branch).await?.is_some() => {
            tracing::warn!(error = %e, repository = %repo.id, branch, "the work branch could not be read from its host; starting from the commit read before");
            Ok(())
        }
        Err(e) => Err(e),
    }
}
