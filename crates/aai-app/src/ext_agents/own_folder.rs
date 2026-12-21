//! A plain working folder for tasks without a repository. AmericanAI makes
//! one folder per project (or one for the company), keeps its history with a
//! local git repository that has no remote, and never publishes it.
//!
//! Each task works in its own work folder made from the last kept state, so
//! two tasks at once cannot overwrite each other. When the owner accepts a
//! task its files are put into the project's folder, where later tasks start
//! from them. A file that changed there meanwhile is never overwritten: the
//! task's files stay apart and the owner is told which ones clash.
//!
//! A run can move branches of the shared history, so the state to start from
//! is the commit recorded here, not a branch. Files an agent app would load
//! as its own instructions or configuration (`is_agent_file`) are never kept.

use super::place::{PlaceRecord, place_key};
use crate::AppCore;
use aai_core::id::{CompanyId, ProjectId, TaskId};
use aai_core::{CoreError, CoreResult};
use aai_extagent::{OwnFolder, is_agent_file};
use aai_git::local::{Identity, Repo};
use aai_git::pr::TemplateVars;
use aai_git::worktree::{NewWorktree, WorktreeStatus};
use aai_git::{GitCli, ManagedWorktree};
use aai_runtime::Run;
use aai_tasks::{Task, TaskStatus};
use aai_tools::Workspace;
use aai_workforce::CompanyGit;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use tokio::sync::Mutex;

/// Beyond this a run's files are not copied into the undo store or the list
/// of files; they stay in the task's folder either way.
const MAX_RECORDED_FILES: usize = 2000;
const MAX_FILE_BYTES: usize = 64 * 1024 * 1024;
const BRANCH: &str = "main";

/// One at a time: records and shared history are read, changed and saved.
static FOLDERS: Mutex<()> = Mutex::const_new(());

/// Where a company's or project's folder is and what was kept in it.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct FolderRecord {
    path: PathBuf,
    /// The last commit the app itself made there.
    head: String,
    /// Tasks whose files are not in it yet.
    waiting: BTreeSet<TaskId>,
}

/// Where a task's files are.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "kind")]
pub enum FolderState {
    /// In the task's own folder, until the task is accepted.
    Task,
    /// In the project's folder.
    Kept,
    /// Accepted, but these files changed in the project's folder too.
    Apart { files: Vec<String> },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskFolder {
    /// The folder to open: the task's own, or the project's once kept.
    pub path: PathBuf,
    pub state: FolderState,
    /// Accepted, but not added to the project's folder: what
    /// [`Workspace::resolve`] refuses, such as a link that leads out of it.
    #[serde(default)]
    pub left_out: Vec<String>,
}

fn folder_key(company: CompanyId, project: Option<ProjectId>) -> String {
    match project {
        Some(p) => format!("ext_agent.own_folder.{company}.{p}"),
        None => format!("ext_agent.own_folder.{company}"),
    }
}

fn identity() -> Identity {
    Identity::new("AmericanAI", "app@americanai.invalid")
}

/// What a commit holds: path to object id; links and submodules are left out.
async fn files_of(repo: &Repo, commit: &str) -> CoreResult<BTreeMap<String, String>> {
    let tree = repo.ls_tree(commit).await?;
    Ok(tree
        .into_iter()
        .filter(|e| e.kind == "blob" && e.mode != "120000")
        .map(|e| (e.path, e.id))
        .collect())
}

/// The part of `path` that `folder` refuses, for example a link or junction
/// that leads out of it. `None` when the path stays inside.
fn refused(folder: &Workspace, path: &str) -> Option<String> {
    folder.resolve(path).err()?;
    let ends = path.match_indices('/').map(|(i, _)| i);
    ends.map(|i| &path[..i])
        .find(|p| folder.resolve(p).is_err())
        .or(Some(path))
        .map(str::to_owned)
}

/// Commit everything in `repo`'s folder except agent files and what lies
/// behind a link that leads out of it, on top of what is there. Returns the
/// commit and those links.
async fn commit_all(repo: &Repo, message: &str) -> CoreResult<(String, BTreeSet<String>)> {
    let left_out = repo.add_all_inside().await?.into_iter().collect();
    let mut agent: Vec<String> = repo
        .status()
        .await?
        .entries
        .into_iter()
        .map(|e| e.path)
        .chain(files_of(repo, "HEAD").await?.into_keys())
        .filter(|p| is_agent_file(p))
        .collect();
    agent.sort();
    agent.dedup();
    repo.forget(&agent).await?;
    if repo.status().await?.entries.iter().any(|e| e.is_staged()) {
        repo.commit(message, &identity()).await?;
    }
    Ok((repo.head_commit().await?, left_out))
}

fn io_error(doing: &str, path: &Path, e: std::io::Error) -> CoreError {
    CoreError::Internal(format!("{doing} {}: {e}", path.display()))
}

fn read_file(path: &Path) -> CoreResult<Option<Vec<u8>>> {
    match std::fs::read(path) {
        Ok(b) => Ok(Some(b)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(io_error("reading", path, e)),
    }
}

async fn blob(repo: &Repo, id: Option<&String>) -> CoreResult<Option<Vec<u8>>> {
    Ok(match id {
        Some(id) => Some(repo.blob(id, MAX_FILE_BYTES).await?),
        None => None,
    })
}

impl AppCore {
    /// The owner's git settings (signing, hooks, filters) have no say here.
    fn own_git(&self) -> GitCli {
        // A clone, so it keeps out of an update of Git too.
        (self.git.cli().clone()).hermetic(self.workspaces_dir().join(".no-git-config"))
    }

    fn own_company_git(&self) -> CompanyGit {
        CompanyGit::new(
            self.db.clone(),
            self.git.clone(),
            self.own_git(),
            self.workspaces_dir(),
        )
    }

    /// The company's own folder, where its employees' files are.
    fn company_folder(&self, company: CompanyId) -> CoreResult<PathBuf> {
        let worktrees = self.own_company_git().worktree_root(company)?;
        Ok(worktrees
            .parent()
            .map_or_else(|| worktrees.clone(), Path::to_path_buf))
    }

    async fn folder_record(&self, task: &Task) -> CoreResult<FolderRecord> {
        let key = folder_key(task.company, task.project);
        if let Some(r) = self.db.settings().get::<FolderRecord>(&key).await?
            && r.path.is_dir()
        {
            return Ok(r);
        }
        let name = match task.project {
            Some(p) => aai_git::pr::slugify(&self.tasks.get_project(p).await?.name, 40),
            None => "general".into(),
        };
        let name = if name.is_empty() {
            "project".into()
        } else {
            name
        };
        let parent = self.company_folder(task.company)?.join("projects");
        let mut path = parent.join(&name);
        // The name may be taken: by another project, or by employees' files.
        let mut n = 2;
        while path.exists() {
            path = parent.join(format!("{name}-{n}"));
            n += 1;
        }
        std::fs::create_dir_all(&path).map_err(|e| io_error("creating", &path, e))?;
        let repo = self.own_git().init(&path, BRANCH).await?;
        // Files are kept byte for byte.
        let attributes = path.join(".gitattributes");
        std::fs::write(&attributes, "* -text\n")
            .map_err(|e| io_error("writing", &attributes, e))?;
        repo.add_all().await?;
        let head = repo.commit("New folder", &identity()).await?;
        let record = FolderRecord {
            path,
            head,
            waiting: BTreeSet::new(),
        };
        self.db.settings().set(&key, &record).await?;
        Ok(record)
    }

    /// The task's own work folder, made from what the project has now, and
    /// what the launch gate has to look at around it.
    pub(super) async fn own_worktree(
        &self,
        task: &Task,
        run: &Run,
    ) -> CoreResult<(ManagedWorktree, OwnFolder)> {
        let _one = FOLDERS.lock().await;
        let mut record = self.folder_record(task).await?;
        self.keep_waiting(task.company, task.project, &mut record)
            .await?;
        let manager = self.own_company_git().worktrees(task.company)?;
        let existing = manager
            .list(&record.path)
            .await?
            .into_iter()
            .find(|w| w.task_id == Some(task.id) && w.status == WorktreeStatus::Active);
        let worktree = match existing {
            Some(w) => w,
            None => {
                manager
                    .create(NewWorktree {
                        repo_root: record.path.clone(),
                        repository_id: None,
                        base_ref: record.head.clone(),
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
                    .await?
            }
        };
        record.waiting.insert(task.id);
        self.db
            .settings()
            .set(&folder_key(task.company, task.project), &record)
            .await?;
        let folder = TaskFolder {
            path: worktree.path.clone(),
            state: FolderState::Task,
            left_out: Vec::new(),
        };
        self.set_folder(task.id, folder).await?;
        let company = self.company_folder(task.company)?;
        let mut around = vec![record.path];
        around.extend(
            worktree
                .path
                .ancestors()
                .skip(1)
                .take_while(|p| p.starts_with(&company))
                .map(Path::to_path_buf),
        );
        Ok((worktree, OwnFolder { around }))
    }

    async fn set_folder(&self, task: TaskId, folder: TaskFolder) -> CoreResult<()> {
        let key = place_key(task);
        let saved = self.db.settings().get::<PlaceRecord>(&key).await?;
        let place = PlaceRecord {
            folder: Some(folder),
            ..saved.unwrap_or_default()
        };
        self.db.settings().set(&key, &place).await?;
        Ok(())
    }

    /// Put the files `run` left into the list of files and the undo store.
    /// The run has ended; a file that cannot be recorded is logged and stays
    /// where it is.
    pub(super) async fn record_own_results(&self, run: &Run, w: &ManagedWorktree) {
        if let Err(e) = self.try_record(run, w).await {
            tracing::warn!(run = %run.id, error = %e, "the files of an agent app's run could not all be listed");
        }
    }

    async fn try_record(&self, run: &Run, w: &ManagedWorktree) -> CoreResult<()> {
        let repo = self.own_git().at(&w.path);
        let before = files_of(&repo, &w.base_commit).await?;
        let mut paths: BTreeSet<String> = repo
            .status()
            .await?
            .entries
            .into_iter()
            .flat_map(|e| std::iter::once(e.path).chain(e.orig_path))
            .collect();
        // The run may have made commits itself.
        for f in repo.changed_files(&w.base_commit, "HEAD").await? {
            paths.insert(f.path);
        }
        if paths.len() > MAX_RECORDED_FILES {
            return Err(CoreError::Invalid(format!(
                "{} files are more than are listed",
                paths.len()
            )));
        }
        let folder = Workspace::new(&w.path)?;
        for path in paths {
            let Ok(at) = folder.resolve(&path) else {
                tracing::warn!(path, "a file outside the task's folder is not listed");
                continue;
            };
            let old = blob(&repo, before.get(&path)).await?;
            if at.abs().is_dir() || read_file(at.abs())? == old {
                continue;
            }
            if let Err(e) = self
                .undo
                .record_outside_write(run.id, run.employee_id, at.abs(), old)
                .await
            {
                tracing::warn!(path, error = %e, "a file of an agent app's run is not listed");
            }
        }
        Ok(())
    }

    /// Put the files of an accepted task into its project's folder. Called
    /// when a task is accepted; a failure is logged and tried again before
    /// the next task starts and when the folder is opened.
    pub(crate) async fn keep_after_acceptance(&self, task: &Task) {
        let key = folder_key(task.company, task.project);
        let _one = FOLDERS.lock().await;
        let kept = async {
            match self.db.settings().get::<FolderRecord>(&key).await? {
                Some(mut record) => {
                    self.keep_waiting(task.company, task.project, &mut record)
                        .await
                }
                None => Ok(()),
            }
        };
        if let Err(e) = kept.await {
            tracing::warn!(task = %task.id, error = %e, "the task's files are not in the project's folder yet");
        }
    }

    async fn keep_waiting(
        &self,
        company: CompanyId,
        project: Option<ProjectId>,
        record: &mut FolderRecord,
    ) -> CoreResult<()> {
        let key = folder_key(company, project);
        for id in record.waiting.clone() {
            match self.tasks.get_task(id).await.map_err(CoreError::from) {
                Ok(t) if !t.status.is_terminal() => continue,
                Ok(t) if t.status == TaskStatus::Completed => {
                    let folder = self.keep_task(&t, record).await?;
                    self.set_folder(id, folder).await?;
                }
                // What was cancelled is not kept; its files stay in its folder.
                Ok(_) | Err(CoreError::NotFound { .. }) => {}
                Err(e) => return Err(e),
            }
            record.waiting.remove(&id);
            self.db.settings().set(&key, &*record).await?;
        }
        Ok(())
    }

    /// Copy what `task` changed into the project's folder, all or nothing.
    async fn keep_task(&self, task: &Task, record: &mut FolderRecord) -> CoreResult<TaskFolder> {
        let kept = |left_out: BTreeSet<String>| TaskFolder {
            path: record.path.clone(),
            state: FolderState::Kept,
            left_out: left_out.into_iter().collect(),
        };
        let manager = self.own_company_git().worktrees(task.company)?;
        let Some(w) = manager
            .list(&record.path)
            .await?
            .into_iter()
            .find(|w| w.task_id == Some(task.id))
        else {
            return Ok(kept(BTreeSet::new()));
        };
        let theirs = self.own_git().at(&w.path);
        let (tip, mut left_out) = commit_all(&theirs, &task.title).await?;
        let before = files_of(&theirs, &w.base_commit).await?;
        let after = files_of(&theirs, &tip).await?;
        let main = Workspace::new(&record.path)?;
        let own = Workspace::new(&w.path)?;

        let mut writes = Vec::new();
        let mut clash = Vec::new();
        for path in before.keys().chain(after.keys()).collect::<BTreeSet<_>>() {
            let (old, new) = (before.get(path), after.get(path));
            if old == new || is_agent_file(path) {
                continue;
            }
            // The run may have committed such files itself.
            if let Some(p) = refused(&own, path).or_else(|| refused(&main, path)) {
                left_out.insert(p);
                continue;
            }
            let at = main.resolve(path)?.abs().to_path_buf();
            if at.is_dir() {
                clash.push(path.clone());
                continue;
            }
            let now = read_file(&at)?;
            let new = blob(&theirs, new).await?;
            if now == new {
                continue;
            }
            if now == blob(&theirs, old).await? {
                writes.push((at, new));
            } else {
                clash.push(path.clone());
            }
        }
        if !clash.is_empty() {
            return Ok(TaskFolder {
                path: w.path,
                state: FolderState::Apart { files: clash },
                left_out: left_out.into_iter().collect(),
            });
        }
        for (at, bytes) in writes {
            let done = match bytes {
                Some(b) => at
                    .parent()
                    .map_or(Ok(()), std::fs::create_dir_all)
                    .and_then(|()| std::fs::write(&at, b)),
                None => std::fs::remove_file(&at),
            };
            done.map_err(|e| io_error("writing", &at, e))?;
        }
        let ours = self.own_git().at(&record.path);
        // A run may have moved the branch; what is on disk stays.
        ours.reset_to(&record.head).await?;
        let kept = kept(left_out);
        // A link the owner put there is theirs: not stored, and left as it is.
        (record.head, _) = commit_all(&ours, &task.title).await?;
        Ok(kept)
    }
}
