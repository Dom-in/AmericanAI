//! Worktree manager: one isolated working directory per agent/task.
//!
//! Parallel agents never share a checkout. Each gets its own `git worktree` on
//! its own branch under a managed directory, so one agent's uncommitted files,
//! index and HEAD cannot disturb another's. A registry table records which
//! employee/task owns which worktree so the mapping survives restarts;
//! [`WorktreeManager::reconcile`] repairs it against reality on startup.
//!
//! Isolation prevents accidental overwrites while working, but two branches
//! can still change the same file. [`WorktreeManager::detect_overlaps`]
//! reports that BEFORE integration, from each worktree's diff against the
//! commit it forked from.

use crate::error::{GitError, GitResult};
use crate::ids::{RepositoryId, WorktreeId, enum_parse, enum_str, parse_id, parse_opt_id};
use crate::local::{DiffTarget, GitAuth, GitCli, Repo, WorktreeInfo};
use crate::pr::{TemplateVars, Templates, sanitize_branch, slugify};
use aai_core::id::{EmployeeId, TaskId};
use aai_storage::{StorageError, parse_ts, ts};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::{Row, SqlitePool};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorktreeStatus {
    Active,
    /// Registered, but the directory or git's record of it is gone.
    Stale,
    Removed,
}

/// Where new work folders of a repository start for one branch: the commit
/// the app itself last read, kept outside git so no work folder can move it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StartPoint {
    pub branch: String,
    pub commit: String,
    /// Fetched by the app from the remote (used as it is), not read from
    /// the local branch (which must still match it).
    pub fetched: bool,
    pub recorded_at: DateTime<Utc>,
}

/// A full commit id (SHA-1 or SHA-256), which names one commit for good.
fn is_object_id(s: &str) -> bool {
    (s.len() == 40 || s.len() == 64) && s.bytes().all(|b| b.is_ascii_hexdigit())
}

/// `refs/heads/<branch>` unless `branch` is already a full ref.
fn full_ref(branch: &str) -> String {
    if branch.starts_with("refs/") {
        branch.to_string()
    } else {
        format!("refs/heads/{branch}")
    }
}

fn short(commit: &str) -> &str {
    commit.get(..10).unwrap_or(commit)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ManagedWorktree {
    pub id: WorktreeId,
    pub repository_id: Option<RepositoryId>,
    /// The main repository this worktree belongs to.
    pub repo_root: PathBuf,
    pub path: PathBuf,
    pub branch: String,
    pub base_ref: String,
    /// The commit the branch was created from.
    pub base_commit: String,
    pub employee_id: Option<EmployeeId>,
    pub task_id: Option<TaskId>,
    pub status: WorktreeStatus,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone)]
pub struct NewWorktree {
    pub repo_root: PathBuf,
    pub repository_id: Option<RepositoryId>,
    /// Branch, tag or commit to start from (e.g. `main`).
    pub base_ref: String,
    /// Task/employee the worktree is for; also feeds the branch template.
    pub vars: TemplateVars,
    /// Use exactly this branch name instead of the template.
    pub branch: Option<String>,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct RemoveOptions {
    /// Remove even with uncommitted changes (they are lost) and delete an unmerged branch.
    pub force: bool,
    /// Also delete the worktree's branch.
    pub delete_branch: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReconcileReport {
    /// Registered as active but missing on disk or unknown to git; now marked stale.
    pub stale: Vec<ManagedWorktree>,
    /// Previously stale, found intact again; now active.
    pub revived: Vec<ManagedWorktree>,
    /// Worktrees git knows under the managed directory that have no registry row.
    pub untracked: Vec<WorktreeInfo>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OverlapHolder {
    pub worktree_id: WorktreeId,
    pub branch: String,
    pub employee_id: Option<EmployeeId>,
    pub task_id: Option<TaskId>,
}

/// A path changed in more than one active worktree.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PathOverlap {
    pub path: String,
    pub holders: Vec<OverlapHolder>,
}

/// Comparable form of a filesystem path: resolved through its nearest
/// existing ancestor (so a deleted directory under a short 8.3 name such as
/// `RUNNER~1` still matches git's long form), forward slashes, no verbatim
/// prefix, case-folded on Windows.
pub(crate) fn path_key(p: &Path) -> String {
    let resolved = resolve_existing_prefix(p);
    let mut s = resolved.to_string_lossy().replace('\\', "/");
    if let Some(rest) = s.strip_prefix("//?/") {
        s = rest.to_string();
    }
    let s = s.trim_end_matches('/').to_string();
    if cfg!(windows) { s.to_lowercase() } else { s }
}

/// Canonicalizes the longest existing ancestor of `p` and re-appends the
/// missing tail. Falls back to `p` unchanged if no ancestor resolves.
fn resolve_existing_prefix(p: &Path) -> PathBuf {
    let mut tail = Vec::new();
    let mut cur = p;
    loop {
        if let Ok(base) = std::fs::canonicalize(cur) {
            return tail.iter().rev().fold(base, |acc, part| acc.join(part));
        }
        match (cur.parent(), cur.file_name()) {
            (Some(parent), Some(name)) => {
                tail.push(name.to_os_string());
                cur = parent;
            }
            _ => return p.to_path_buf(),
        }
    }
}

/// Where a repository lives on its host, from the app's own record of it
/// (its provider account), never from a clone's git settings.
#[async_trait::async_trait]
pub trait HostAddress: Send + Sync {
    /// The URL to fetch repository `id` from, and the credential for it;
    /// `None` when the repository has no host account in the app.
    async fn host_address(&self, id: RepositoryId) -> GitResult<Option<(String, Option<GitAuth>)>>;
}

#[derive(Clone)]
pub struct WorktreeManager {
    pool: SqlitePool,
    cli: GitCli,
    root: PathBuf,
    templates: Templates,
    hosts: Option<std::sync::Arc<dyn HostAddress>>,
}

const COLS: &str = "id, repository_id, repo_root, path, branch, base_ref, base_commit, employee_id, task_id, status, created_at, updated_at";

impl WorktreeManager {
    /// `managed_root` is the directory worktrees are created under
    /// (`<managed_root>/<repo-name>/<branch>`). It must be outside any repository.
    pub fn new(pool: SqlitePool, cli: GitCli, managed_root: impl Into<PathBuf>) -> Self {
        Self {
            pool,
            cli,
            root: managed_root.into(),
            templates: Templates::default(),
            hosts: None,
        }
    }

    /// How to reach a repository's host, for the first start point of a
    /// repository with a host account. Without it, such a repository gets
    /// no new work folder until its start point was read.
    pub fn with_hosts(mut self, hosts: std::sync::Arc<dyn HostAddress>) -> Self {
        self.hosts = Some(hosts);
        self
    }

    /// Use these templates (only `branch` matters here) for naming.
    pub fn with_templates(mut self, templates: Templates) -> Self {
        self.templates = templates;
        self
    }

    pub fn managed_root(&self) -> &Path {
        &self.root
    }

    /// Create a worktree on a new branch for one agent/task and register it.
    pub async fn create(&self, new: NewWorktree) -> GitResult<ManagedWorktree> {
        let repo = self.cli.open(&new.repo_root).await?;
        let branch = match &new.branch {
            Some(b) => sanitize_branch(b)?,
            None => self.templates.branch_name(&new.vars)?,
        };
        if repo.branch_exists(&branch).await? {
            // The same task's folder was cleaned up and its branch kept: the
            // work goes on from that branch.
            if let Some(old) = self.cleaned_up(&new, &branch).await? {
                return self.put_back(&repo, old, new.vars.employee_id).await;
            }
            return Err(GitError::Conflict(format!(
                "branch '{branch}' already exists; another worktree or task owns it"
            )));
        }
        let base_commit = match new.repository_id {
            Some(id) if !is_object_id(&new.base_ref) => {
                self.start_from(&repo, &new.repo_root, id, &new.base_ref)
                    .await?
            }
            _ => repo.rev_parse(&new.base_ref).await?,
        };
        let repo_dir = new
            .repo_root
            .file_name()
            .map(|n| slugify(&n.to_string_lossy(), 40))
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "repo".into());
        let path = self.root.join(repo_dir).join(branch.replace('/', "-"));
        if path.exists() {
            return Err(GitError::Conflict(format!(
                "worktree directory already exists: {}",
                path.display()
            )));
        }
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        repo.worktree_add(&path, &branch, &base_commit).await?;

        let now = aai_core::now();
        let record = ManagedWorktree {
            id: WorktreeId::new(),
            repository_id: new.repository_id,
            repo_root: new.repo_root.clone(),
            path: path.clone(),
            branch: branch.clone(),
            base_ref: new.base_ref.clone(),
            base_commit,
            employee_id: new.vars.employee_id,
            task_id: new.vars.task_id,
            status: WorktreeStatus::Active,
            created_at: now,
            updated_at: now,
        };
        if let Err(e) = self.insert(&record).await {
            // Do not leave an unregistered worktree behind; report both failures if cleanup fails too.
            let cleanup = async {
                repo.worktree_remove(&path, true).await?;
                repo.delete_branch(&branch, true).await
            };
            return Err(match cleanup.await {
                Ok(()) => e.into(),
                Err(c) => GitError::Io(format!(
                    "could not register worktree ({e}) and could not remove it again ({c})"
                )),
            });
        }
        Ok(record)
    }

    /// The cleaned-up worktree this task had on `branch` ([`Self::clean_up`]).
    async fn cleaned_up(
        &self,
        new: &NewWorktree,
        branch: &str,
    ) -> GitResult<Option<ManagedWorktree>> {
        let Some(task) = new.vars.task_id else {
            return Ok(None);
        };
        let row = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {COLS} FROM git_worktrees WHERE repo_root=? AND branch=? AND task_id=? \
             AND status='removed' ORDER BY updated_at DESC LIMIT 1"
        )))
        .bind(path_key(&new.repo_root))
        .bind(branch)
        .bind(task.to_string())
        .fetch_optional(&self.pool)
        .await?;
        let old = row.map(|r| from_row(&r)).transpose()?;
        Ok(old.filter(|w| w.repository_id == new.repository_id && self.manages(&w.path)))
    }

    /// Make the folder of a cleaned-up worktree again, on its kept branch.
    /// `base_commit` stays the commit the task started from, so everything
    /// done since is still shown as changed.
    async fn put_back(
        &self,
        repo: &Repo,
        old: ManagedWorktree,
        employee: Option<EmployeeId>,
    ) -> GitResult<ManagedWorktree> {
        if old.path.exists() {
            return Err(GitError::Conflict(format!(
                "worktree directory already exists: {}",
                old.path.display()
            )));
        }
        if let Some(parent) = old.path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        repo.worktree_add_existing(&old.path, &old.branch).await?;
        let now = aai_core::now();
        sqlx::query(
            "UPDATE git_worktrees SET status='active', employee_id=?, updated_at=? WHERE id=?",
        )
        .bind(employee.map(|e| e.to_string()))
        .bind(ts(now))
        .bind(old.id.to_string())
        .execute(&self.pool)
        .await?;
        Ok(ManagedWorktree {
            employee_id: employee,
            status: WorktreeStatus::Active,
            updated_at: now,
            ..old
        })
    }

    /// Whether `path` is the place inside the managed directory it says it
    /// is. Links are followed, so a folder (or one above it) replaced by a
    /// link does not count, wherever the link leads.
    pub fn manages(&self, path: &Path) -> bool {
        let Ok(rel) = path.strip_prefix(&self.root) else {
            return false;
        };
        let rel = rel.to_string_lossy().replace('\\', "/");
        let rel = if cfg!(windows) {
            rel.to_lowercase()
        } else {
            rel
        };
        !rel.is_empty() && path_key(path) == format!("{}/{rel}", path_key(&self.root))
    }

    /// Where a new work folder of repository `id` starts when asked for
    /// `branch`. Every work folder shares the clone's branches and can move
    /// them (`git update-ref`), so the branch itself is not trusted: the
    /// commit comes from the app's own record ([`StartPoint`]). A record the
    /// app fetched from the remote is used as it is; one taken from the local
    /// branch must still match it, or nothing starts until the owner fetches
    /// again. Without a record, the branch as it is now becomes the record.
    async fn start_from(
        &self,
        repo: &Repo,
        repo_root: &Path,
        id: RepositoryId,
        branch: &str,
    ) -> GitResult<String> {
        // Only a local branch has a recorded start point. Any other ref
        // (`origin/main`, `refs/remotes/...`, a tag) can be moved from a work
        // folder too and would have no record to check it against.
        let plain = branch.strip_prefix("refs/heads/").unwrap_or(branch);
        if plain.starts_with("refs/") || plain.contains("..") {
            return Err(GitError::invalid(format!(
                "new work folders start from a branch name or a full commit id, not \"{branch}\""
            )));
        }
        let local = repo
            .rev_parse(&full_ref(branch))
            .await
            .map_err(|e| match e {
                GitError::Command { .. } => GitError::invalid(format!(
                    "there is no branch \"{branch}\" here to start new work from"
                )),
                other => other,
            });
        match self.start_point(id, branch).await? {
            Some(p) if p.fetched => Ok(p.commit),
            Some(p) => {
                let local = local?;
                if local == p.commit {
                    return Ok(local);
                }
                Err(GitError::Conflict(format!(
                    "The branch \"{branch}\" was moved since the app last read it: it was at {}, \
                     now it is at {}. New work could start from changes nobody checked, so no new \
                     work folder is made from it. The owner or an admin can press \"Read again\" \
                     under \"Where new work starts\" on the repository's Actions tab.",
                    short(&p.commit),
                    short(&local)
                )))
            }
            None => self.first_start_point(repo_root, id, branch, local).await,
        }
    }

    /// The first start point of a repository. With a host account it is read
    /// from the host, as "Read again" does: the local branch may already have
    /// been moved by a work folder of an earlier version, so it is never used,
    /// and nothing starts while the host cannot be reached. Without one, the
    /// local branch as it is now (trust on first use; the screen says so).
    async fn first_start_point(
        &self,
        repo_root: &Path,
        id: RepositoryId,
        branch: &str,
        local: GitResult<String>,
    ) -> GitResult<String> {
        let unreachable = |why: String| {
            GitError::Conflict(format!(
                "No new work folder was made: where new work starts has not been read from the \
                 repository's host yet, and the host could not be reached ({why}). The local \
                 branch is not used instead, because a work folder could have moved it. Try \
                 again when the host can be reached, or press \"Read again\" under \"Where new \
                 work starts\" on the repository's Actions tab."
            ))
        };
        let address = match &self.hosts {
            Some(hosts) => hosts
                .host_address(id)
                .await
                .map_err(|e| unreachable(e.to_string()))?,
            None if self.has_host_account(id).await? => {
                return Err(unreachable(
                    "this part of the app does not reach hosts".into(),
                ));
            }
            None => None,
        };
        match address {
            Some((url, auth)) => Ok(self
                .refresh_start_point(repo_root, id, branch, Some((&url, auth.as_ref())))
                .await
                .map_err(|e| unreachable(e.to_string()))?
                .commit),
            None => {
                // A start point the app once read from the host for this same
                // clone is kept even when that repository's record was removed
                // (its account deleted, say): reconnecting the clone without an
                // account does not turn a moved branch into the start.
                if let Some(kept) = self.kept_start_point(repo_root, branch).await? {
                    self.record_start_point(repo_root, id, branch, &kept, true)
                        .await?;
                    return Ok(kept);
                }
                let local = local?;
                self.record_start_point(repo_root, id, branch, &local, false)
                    .await?;
                Ok(local)
            }
        }
    }

    /// The newest start point read from a host for the clone at
    /// `repo_root`, under any repository record, past or present.
    async fn kept_start_point(&self, repo_root: &Path, branch: &str) -> GitResult<Option<String>> {
        let row = sqlx::query(
            "SELECT commit_id FROM git_start_points \
             WHERE repo_root=? AND branch=? AND source='remote' \
             ORDER BY recorded_at DESC LIMIT 1",
        )
        .bind(path_key(repo_root))
        .bind(branch)
        .fetch_optional(&self.pool)
        .await
        .map_err(StorageError::from)?;
        Ok(row.map(|r| r.get("commit_id")))
    }

    async fn has_host_account(&self, id: RepositoryId) -> GitResult<bool> {
        let row = sqlx::query("SELECT account_id FROM git_repositories WHERE id=?")
            .bind(id.to_string())
            .fetch_optional(&self.pool)
            .await
            .map_err(StorageError::from)?;
        Ok(row.is_some_and(|r| r.get::<Option<String>, _>("account_id").is_some()))
    }

    /// The app's record of where new work folders of repository `id` start
    /// when asked for `branch`.
    pub async fn start_point(
        &self,
        id: RepositoryId,
        branch: &str,
    ) -> GitResult<Option<StartPoint>> {
        let row = sqlx::query(
            "SELECT commit_id, source, recorded_at FROM git_start_points \
             WHERE repository_id=? AND branch=?",
        )
        .bind(id.to_string())
        .bind(branch)
        .fetch_optional(&self.pool)
        .await
        .map_err(StorageError::from)?;
        row.map(|r| -> GitResult<StartPoint> {
            Ok(StartPoint {
                branch: branch.to_string(),
                commit: r.get("commit_id"),
                fetched: r.get::<String, _>("source") == "remote",
                recorded_at: parse_ts(&r.get::<String, _>("recorded_at"))?,
            })
        })
        .transpose()
    }

    async fn record_start_point(
        &self,
        repo_root: &Path,
        id: RepositoryId,
        branch: &str,
        commit: &str,
        fetched: bool,
    ) -> GitResult<StartPoint> {
        let now = aai_core::now();
        sqlx::query(
            "INSERT INTO git_start_points \
             (repository_id, repo_root, branch, commit_id, source, recorded_at) \
             VALUES (?,?,?,?,?,?) ON CONFLICT (repository_id, branch) DO UPDATE SET \
             repo_root=excluded.repo_root, commit_id=excluded.commit_id, \
             source=excluded.source, recorded_at=excluded.recorded_at",
        )
        .bind(id.to_string())
        .bind(path_key(repo_root))
        .bind(branch)
        .bind(commit)
        .bind(if fetched { "remote" } else { "local" })
        .bind(ts(now))
        .execute(&self.pool)
        .await
        .map_err(StorageError::from)?;
        Ok(StartPoint {
            branch: branch.to_string(),
            commit: commit.to_string(),
            fetched,
            recorded_at: now,
        })
    }

    /// Read where new work folders start again, as the owner asked. With
    /// `remote` (the URL in the app's own record of the repository, never
    /// the clone's `.git/config`, which any work folder can rewrite): the
    /// commit is asked of the remote from an empty repository with no user
    /// or system git settings, then fetched into the clone under a ref of the
    /// app's own and checked to be that same commit. Without a URL, the
    /// local `branch` as it is now. Only the app calls this, for a person
    /// allowed to; employees never do.
    pub async fn refresh_start_point(
        &self,
        repo_root: &Path,
        id: RepositoryId,
        branch: &str,
        remote: Option<(&str, Option<&GitAuth>)>,
    ) -> GitResult<StartPoint> {
        let repo = self.cli.open(repo_root).await?;
        let Some((url, auth)) = remote else {
            let commit = repo.rev_parse(&full_ref(branch)).await?;
            return self
                .record_start_point(repo_root, id, branch, &commit, false)
                .await;
        };
        let plain = branch.trim_start_matches("refs/heads/");
        let commit = self.remote_commit(url, plain, auth).await?;
        let into = format!("refs/aai/start/{plain}");
        repo.fetch_branch(url, plain, &into, auth).await?;
        let fetched = repo.rev_parse(&into).await?;
        if fetched != commit {
            return Err(GitError::Conflict(format!(
                "The remote says \"{plain}\" is at {}, but fetching it into the clone brought {}. \
                 The clone's git settings may send fetches somewhere else; nothing was recorded.",
                short(&commit),
                short(&fetched)
            )));
        }
        self.record_start_point(repo_root, id, branch, &commit, true)
            .await
    }

    /// The commit `branch` names on `url`, asked from a new, empty
    /// repository with no system or user git settings, so nothing a work
    /// folder wrote (`url.*.insteadOf`, `include.path`) takes part.
    async fn remote_commit(
        &self,
        url: &str,
        branch: &str,
        auth: Option<&GitAuth>,
    ) -> GitResult<String> {
        let dir = std::env::temp_dir().join(format!("aai-start-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir)?;
        let empty = dir.join("gitconfig");
        let asked = async {
            std::fs::write(&empty, "")?;
            let clean = self.cli.clone().hermetic(&empty);
            let probe = clean.init_bare(&dir.join("probe.git"), "main").await?;
            probe.ls_remote_branch(url, branch, auth).await
        }
        .await;
        if let Err(e) = std::fs::remove_dir_all(&dir) {
            tracing::warn!(error = %e, dir = %dir.display(), "could not remove a temporary folder");
        }
        asked?.ok_or_else(|| GitError::invalid(format!("the remote has no branch \"{branch}\"")))
    }

    async fn insert(&self, w: &ManagedWorktree) -> Result<(), StorageError> {
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "INSERT INTO git_worktrees ({COLS}) VALUES (?,?,?,?,?,?,?,?,?,?,?,?)"
        )))
        .bind(w.id.to_string())
        .bind(w.repository_id.map(|r| r.to_string()))
        .bind(path_key(&w.repo_root))
        .bind(w.path.to_string_lossy().into_owned())
        .bind(&w.branch)
        .bind(&w.base_ref)
        .bind(&w.base_commit)
        .bind(w.employee_id.map(|e| e.to_string()))
        .bind(w.task_id.map(|t| t.to_string()))
        .bind(enum_str(&w.status)?)
        .bind(ts(w.created_at))
        .bind(ts(w.updated_at))
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    async fn set_status(&self, id: WorktreeId, status: WorktreeStatus) -> Result<(), StorageError> {
        sqlx::query("UPDATE git_worktrees SET status=?, updated_at=? WHERE id=?")
            .bind(enum_str(&status)?)
            .bind(ts(aai_core::now()))
            .bind(id.to_string())
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn get(&self, id: WorktreeId) -> GitResult<Option<ManagedWorktree>> {
        let row = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {COLS} FROM git_worktrees WHERE id=?"
        )))
        .bind(id.to_string())
        .fetch_optional(&self.pool)
        .await?;
        Ok(row.map(|r| from_row(&r)).transpose()?)
    }

    /// Registered worktrees of a repository that are not removed (active and stale).
    pub async fn list(&self, repo_root: &Path) -> GitResult<Vec<ManagedWorktree>> {
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!("SELECT {COLS} FROM git_worktrees WHERE repo_root=? AND status != 'removed' ORDER BY created_at")))
            .bind(path_key(repo_root))
            .fetch_all(&self.pool)
            .await?;
        Ok(rows.iter().map(from_row).collect::<Result<_, _>>()?)
    }

    /// Every active worktree, across repositories.
    pub async fn list_active(&self) -> GitResult<Vec<ManagedWorktree>> {
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {COLS} FROM git_worktrees WHERE status = 'active' ORDER BY created_at"
        )))
        .fetch_all(&self.pool)
        .await?;
        Ok(rows.iter().map(from_row).collect::<Result<_, _>>()?)
    }

    /// Worktrees (not removed) created for a task.
    pub async fn for_task(&self, task: TaskId) -> GitResult<Vec<ManagedWorktree>> {
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!("SELECT {COLS} FROM git_worktrees WHERE task_id=? AND status != 'removed' ORDER BY created_at")))
            .bind(task.to_string())
            .fetch_all(&self.pool)
            .await?;
        Ok(rows.iter().map(from_row).collect::<Result<_, _>>()?)
    }

    /// A handle for running git in the worktree.
    pub fn repo(&self, worktree: &ManagedWorktree) -> Repo {
        self.cli.at(&worktree.path)
    }

    /// Remove a worktree and mark it removed. Without `force`, git refuses
    /// when the worktree has uncommitted changes and nothing is changed.
    pub async fn remove(&self, id: WorktreeId, opts: RemoveOptions) -> GitResult<()> {
        let w = self
            .get(id)
            .await?
            .ok_or_else(|| GitError::not_found("worktree", id))?;
        if w.status == WorktreeStatus::Removed {
            return Ok(());
        }
        let repo = self.cli.open(&w.repo_root).await?;
        if w.path.exists() {
            repo.worktree_remove(&w.path, opts.force).await?;
        } else {
            repo.worktree_prune().await?;
        }
        if opts.delete_branch && repo.branch_exists(&w.branch).await? {
            repo.delete_branch(&w.branch, opts.force).await?;
        }
        self.set_status(id, WorktreeStatus::Removed).await?;
        Ok(())
    }

    /// Every worktree under the managed directory that is not removed
    /// (active and stale), across repositories, newest first.
    pub async fn list_managed(&self) -> GitResult<Vec<ManagedWorktree>> {
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {COLS} FROM git_worktrees WHERE status != 'removed' ORDER BY created_at DESC, id DESC"
        )))
        .fetch_all(&self.pool)
        .await?;
        let mut all = rows.iter().map(from_row).collect::<Result<Vec<_>, _>>()?;
        // As recorded: a folder that is a link now still belongs to the list.
        all.retain(|w| w.path.starts_with(&self.root));
        Ok(all)
    }

    /// Delete a worktree's folder with everything in it and mark it removed.
    /// The branch and its commits stay. This checks nothing about unsaved
    /// work: the caller has shown the person what is lost.
    ///
    /// The folder is deleted here and not by `git worktree remove`, because a
    /// link or Windows junction inside it must be removed as a link, never
    /// followed. It is moved aside first, in one step: from then on nobody
    /// writes into it, and where a program still has a file open (Windows)
    /// the move is refused before anything is lost. Files that then cannot
    /// be deleted are deleted by cleaning up again.
    pub async fn clean_up(&self, id: WorktreeId) -> GitResult<()> {
        let w = self
            .get(id)
            .await?
            .ok_or_else(|| GitError::not_found("worktree", id))?;
        if w.status == WorktreeStatus::Removed {
            return Ok(());
        }
        let aside = self.root.join(format!(".removing-{id}"));
        // `symlink_metadata`: a link left in place of the folder is not "gone".
        match std::fs::symlink_metadata(&w.path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                // Nothing left to lose; a clone that is gone too has no
                // record to prune.
                match self.cli.open(&w.repo_root).await {
                    Ok(repo) => repo.worktree_prune().await?,
                    Err(e) => {
                        tracing::warn!(error = %e, "the repository of a missing worktree could not be opened")
                    }
                }
            }
            Err(e) => return Err(e.into()),
            Ok(_) => {
                if !self.manages(&w.path) {
                    return Err(GitError::invalid(format!(
                        "{} is not a work folder of this app any more; nothing was deleted",
                        w.path.display()
                    )));
                }
                let repo = self.cli.open(&w.repo_root).await?;
                // What an earlier attempt left would be in the way.
                delete_folder(&aside).await?;
                std::fs::rename(&w.path, &aside).map_err(|e| {
                    GitError::Conflict(format!(
                        "a program still uses this folder, so nothing was deleted ({e}); \
                         close it and clean up again"
                    ))
                })?;
                repo.worktree_prune().await?;
            }
        }
        delete_folder(&aside).await?;
        self.set_status(id, WorktreeStatus::Removed).await?;
        Ok(())
    }

    /// `git worktree prune`, then [`reconcile`](Self::reconcile).
    pub async fn prune(&self, repo_root: &Path) -> GitResult<ReconcileReport> {
        self.cli.open(repo_root).await?.worktree_prune().await?;
        self.reconcile(repo_root).await
    }

    /// Compare the registry with git and the filesystem. Call on startup:
    /// crashes, manual deletions and moved directories are detected here.
    pub async fn reconcile(&self, repo_root: &Path) -> GitResult<ReconcileReport> {
        let repo = self.cli.open(repo_root).await?;
        let actual = repo.worktree_list().await?;
        let known: BTreeMap<String, &WorktreeInfo> =
            actual.iter().map(|w| (path_key(&w.path), w)).collect();
        let registered = self.list(repo_root).await?;
        let mut report = ReconcileReport::default();

        for mut w in registered.clone() {
            let key = path_key(&w.path);
            let intact = w.path.is_dir()
                && known.get(&key).is_some_and(|info| {
                    !info.prunable && info.branch.as_deref() == Some(w.branch.as_str())
                });
            match (w.status, intact) {
                (WorktreeStatus::Active, false) => {
                    self.set_status(w.id, WorktreeStatus::Stale).await?;
                    w.status = WorktreeStatus::Stale;
                    report.stale.push(w);
                }
                (WorktreeStatus::Stale, true) => {
                    self.set_status(w.id, WorktreeStatus::Active).await?;
                    w.status = WorktreeStatus::Active;
                    report.revived.push(w);
                }
                _ => {}
            }
        }

        let managed = path_key(&self.root);
        let registered_keys: Vec<String> = registered.iter().map(|w| path_key(&w.path)).collect();
        for info in &actual {
            let key = path_key(&info.path);
            // A prunable entry's directory is gone: nothing there to adopt.
            if !info.prunable
                && key.starts_with(&format!("{managed}/"))
                && !registered_keys.contains(&key)
            {
                report.untracked.push(info.clone());
            }
        }
        Ok(report)
    }

    /// Paths this worktree has changed since it forked: committed, staged,
    /// unstaged and untracked.
    pub async fn changed_paths(&self, worktree: &ManagedWorktree) -> GitResult<Vec<String>> {
        let repo = self.repo(worktree);
        let fork = repo
            .merge_base(&worktree.base_commit, "HEAD")
            .await?
            .unwrap_or_else(|| worktree.base_commit.clone());
        let mut paths: Vec<String> = Vec::new();
        for f in repo.changed_files_in(&DiffTarget::Against(fork)).await? {
            paths.extend(f.old_path);
            paths.push(f.path);
        }
        paths.extend(
            repo.status()
                .await?
                .untracked()
                .into_iter()
                .map(str::to_string),
        );
        paths.sort();
        paths.dedup();
        Ok(paths)
    }

    /// Paths modified by two or more active worktrees of a repository.
    ///
    /// Run before integrating any branch (and periodically while agents work):
    /// an overlap means the later merge will conflict or silently supersede
    /// someone's change, so the owners should be told now.
    pub async fn detect_overlaps(&self, repo_root: &Path) -> GitResult<Vec<PathOverlap>> {
        let mut by_path: BTreeMap<String, Vec<OverlapHolder>> = BTreeMap::new();
        for w in self
            .list(repo_root)
            .await?
            .into_iter()
            .filter(|w| w.status == WorktreeStatus::Active)
        {
            let holder = OverlapHolder {
                worktree_id: w.id,
                branch: w.branch.clone(),
                employee_id: w.employee_id,
                task_id: w.task_id,
            };
            for path in self.changed_paths(&w).await? {
                by_path.entry(path).or_default().push(holder.clone());
            }
        }
        Ok(by_path
            .into_iter()
            .filter(|(_, h)| h.len() > 1)
            .map(|(path, holders)| PathOverlap { path, holders })
            .collect())
    }
}

fn from_row(r: &sqlx::sqlite::SqliteRow) -> Result<ManagedWorktree, StorageError> {
    let id: String = r.get("id");
    Ok(ManagedWorktree {
        id: parse_id(&id, "worktree")?,
        repository_id: parse_opt_id(r.get("repository_id"), "repository")?,
        repo_root: PathBuf::from(r.get::<String, _>("repo_root")),
        path: PathBuf::from(r.get::<String, _>("path")),
        branch: r.get("branch"),
        base_ref: r.get("base_ref"),
        base_commit: r.get("base_commit"),
        employee_id: parse_opt_id(r.get("employee_id"), "employee")?,
        task_id: parse_opt_id(r.get("task_id"), "task")?,
        status: enum_parse(r.get("status"))?,
        created_at: parse_ts(r.get("created_at"))?,
        updated_at: parse_ts(r.get("updated_at"))?,
    })
}

/// Delete a folder and what is in it, never following a link. None is fine.
async fn delete_folder(path: &Path) -> GitResult<()> {
    let path = path.to_path_buf();
    match tokio::task::spawn_blocking(move || std::fs::remove_dir_all(path))
        .await
        .map_err(|e| GitError::Io(e.to_string()))?
    {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(GitError::Conflict(format!(
            "some files of the folder could not be deleted ({e}); clean up again"
        ))),
        _ => Ok(()),
    }
}
