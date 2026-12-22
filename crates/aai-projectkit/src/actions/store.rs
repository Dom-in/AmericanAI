//! Approved actions and their runs in the database (migration 0101).

use super::{
    ActionDraft, ActionKind, ActionRun, CodeState, MAX_ACTIONS, PinnedFile, RepoAction, RunEnd,
    RunStatus,
};
use crate::error::{KitResult, ProjectKitError};
use aai_core::id::TaskId;
use aai_git::RepositoryId;
use aai_storage::{Db, StorageError, parse_ts, ts};
use chrono::{DateTime, Utc};
use sqlx::sqlite::SqliteRow;
use sqlx::{Row, SqlitePool};
use uuid::Uuid;

/// Finished runs kept per repository. Runs used as proof are always kept.
const KEEP_RUNS: i64 = 50;

#[derive(Clone)]
pub struct RepoActionStore {
    pool: SqlitePool,
}

fn corrupt(what: impl std::fmt::Display) -> ProjectKitError {
    StorageError::Corrupt(format!("repository action {what}")).into()
}

fn id<T: std::str::FromStr>(s: &str, what: &str) -> KitResult<T> {
    s.parse().map_err(|_| corrupt(format!("{what} {s:?}")))
}

fn kind(s: &str) -> KitResult<ActionKind> {
    ActionKind::parse(s).ok_or_else(|| corrupt(format!("kind {s:?}")))
}

fn action(r: &SqliteRow) -> KitResult<RepoAction> {
    let timeout: Option<i64> = r.try_get("timeout_secs")?;
    let pins: String = r.try_get("pinned_files")?;
    Ok(RepoAction {
        id: id(&r.try_get::<String, _>("id")?, "id")?,
        repository_id: id(&r.try_get::<String, _>("repository_id")?, "repository")?,
        draft: ActionDraft {
            kind: kind(&r.try_get::<String, _>("kind")?)?,
            name: r.try_get("name")?,
            command: r.try_get("command")?,
            working_directory: r.try_get("working_directory")?,
            timeout_secs: timeout
                .map(|t| u64::try_from(t).map_err(|_| corrupt(format!("time limit {t}"))))
                .transpose()?,
        },
        pinned_files: serde_json::from_str::<Vec<PinnedFile>>(&pins)
            .map_err(|e| corrupt(format!("files: {e}")))?,
        sha256: r.try_get("sha256")?,
        seal: r.try_get("seal")?,
        approved_by: r.try_get("approved_by")?,
        approved_at: parse_ts(&r.try_get::<String, _>("approved_at")?)?,
    })
}

fn run(r: &SqliteRow) -> KitResult<ActionRun> {
    let status: String = r.try_get("status")?;
    Ok(ActionRun {
        id: id(&r.try_get::<String, _>("id")?, "run id")?,
        action_id: r
            .try_get::<Option<String>, _>("action_id")?
            .map(|s| id(&s, "id"))
            .transpose()?,
        repository_id: id(&r.try_get::<String, _>("repository_id")?, "repository")?,
        task_id: r
            .try_get::<Option<String>, _>("task_id")?
            .map(|s| id(&s, "task"))
            .transpose()?,
        kind: kind(&r.try_get::<String, _>("kind")?)?,
        name: r.try_get("name")?,
        command: r.try_get("command")?,
        sha256: r.try_get("sha256")?,
        folder: r.try_get("folder")?,
        status: RunStatus::parse(&status).ok_or_else(|| corrupt(format!("status {status:?}")))?,
        exit_code: r.try_get("exit_code")?,
        output: r.try_get("output")?,
        output_cut: r.try_get("output_cut")?,
        error: r.try_get("error")?,
        head_commit: r.try_get("head_commit")?,
        tree_digest: r.try_get("tree_digest")?,
        uncommitted: r.try_get("uncommitted")?,
        started_by: r.try_get("started_by")?,
        started_at: parse_ts(&r.try_get::<String, _>("started_at")?)?,
        finished_at: r
            .try_get::<Option<String>, _>("finished_at")?
            .map(|s| parse_ts(&s))
            .transpose()?,
        proof_criterion: r.try_get("proof_criterion")?,
    })
}

impl RepoActionStore {
    pub fn new(db: &Db) -> Self {
        Self {
            pool: db.pool().clone(),
        }
    }

    /// The setup script first, then by name.
    pub async fn list(&self, repo: RepositoryId) -> KitResult<Vec<RepoAction>> {
        sqlx::query("SELECT * FROM repo_actions WHERE repository_id=? ORDER BY kind<>'setup', name COLLATE NOCASE, id")
            .bind(repo.to_string())
            .fetch_all(&self.pool)
            .await?
            .iter()
            .map(action)
            .collect()
    }

    /// Every action of every repository.
    pub async fn all(&self) -> KitResult<Vec<RepoAction>> {
        sqlx::query("SELECT * FROM repo_actions ORDER BY id")
            .fetch_all(&self.pool)
            .await?
            .iter()
            .map(action)
            .collect()
    }

    /// Replace the seal of each `(action, old seal, new seal)`, all or none;
    /// an action whose seal changed meanwhile keeps it.
    pub async fn reseal(&self, seals: &[(Uuid, String, String)]) -> KitResult<()> {
        let mut tx = self.pool.begin().await?;
        for (id, old, new) in seals {
            sqlx::query("UPDATE repo_actions SET seal=? WHERE id=? AND seal=?")
                .bind(new)
                .bind(id.to_string())
                .bind(old)
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    pub async fn get(&self, action_id: Uuid) -> KitResult<RepoAction> {
        let row = sqlx::query("SELECT * FROM repo_actions WHERE id=?")
            .bind(action_id.to_string())
            .fetch_optional(&self.pool)
            .await?
            .ok_or_else(|| ProjectKitError::NotFound(action_id.to_string()))?;
        action(&row)
    }

    /// Store an approved action. With `replaces`, the action with that id and
    /// hash gets the new text; if it changed meanwhile, nothing is stored.
    pub async fn save(&self, a: &RepoAction, replaces: Option<&str>) -> KitResult<()> {
        a.verify()?;
        let repo = a.repository_id.to_string();
        let timeout = a
            .draft
            .timeout_secs
            .map(i64::try_from)
            .transpose()
            .map_err(|_| ProjectKitError::Invalid("the time limit is too large".into()))?;
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let others =
            sqlx::query("SELECT kind, name FROM repo_actions WHERE repository_id=? AND id<>?")
                .bind(&repo)
                .bind(a.id.to_string())
                .fetch_all(&mut *tx)
                .await?;
        if others.len() >= MAX_ACTIONS {
            return Err(ProjectKitError::Invalid(format!(
                "a repository has at most {MAX_ACTIONS} actions"
            )));
        }
        for o in &others {
            if o.try_get::<String, _>("name")? == a.draft.name {
                return Err(ProjectKitError::Conflict(format!(
                    "this repository already has an action called \"{}\"",
                    a.draft.name
                )));
            }
            if a.draft.kind == ActionKind::Setup && o.try_get::<String, _>("kind")? == "setup" {
                return Err(ProjectKitError::Conflict(
                    "this repository already has a setup script; change that one".into(),
                ));
            }
        }
        let done = match replaces {
            None => sqlx::query("INSERT INTO repo_actions (kind, name, command, working_directory, timeout_secs, pinned_files, sha256, seal, approved_by, approved_at, id, repository_id) VALUES (?,?,?,?,?,?,?,?,?,?,?,?)"),
            Some(_) => sqlx::query("UPDATE repo_actions SET kind=?, name=?, command=?, working_directory=?, timeout_secs=?, pinned_files=?, sha256=?, seal=?, approved_by=?, approved_at=? WHERE id=? AND repository_id=? AND sha256=?"),
        }
        .bind(a.draft.kind.as_str())
        .bind(&a.draft.name)
        .bind(&a.draft.command)
        .bind(&a.draft.working_directory)
        .bind(timeout)
        .bind(serde_json::to_string(&a.pinned_files)?)
        .bind(&a.sha256)
        .bind(&a.seal)
        .bind(&a.approved_by)
        .bind(ts(a.approved_at))
        .bind(a.id.to_string())
        .bind(&repo);
        let done = match replaces {
            Some(old) => done.bind(old),
            None => done,
        };
        if done.execute(&mut *tx).await?.rows_affected() != 1 {
            return Err(ProjectKitError::Conflict(
                "this action was changed or removed meanwhile; load it again".into(),
            ));
        }
        tx.commit().await?;
        Ok(())
    }

    /// Remove an action. Its runs stay.
    pub async fn remove(&self, action_id: Uuid) -> KitResult<()> {
        let n = sqlx::query("DELETE FROM repo_actions WHERE id=?")
            .bind(action_id.to_string())
            .execute(&self.pool)
            .await?
            .rows_affected();
        if n == 0 {
            return Err(ProjectKitError::NotFound(action_id.to_string()));
        }
        Ok(())
    }

    /// Record that a run starts, and drop the oldest finished runs. `code`:
    /// what a test runs on.
    pub async fn start_run(&self, r: &ActionRun, code: Option<&CodeState>) -> KitResult<()> {
        let repo = r.repository_id.to_string();
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        sqlx::query("INSERT INTO repo_action_runs (id, action_id, repository_id, task_id, kind, name, command, sha256, folder, status, head_commit, uncommitted, started_by, started_at, code_commit, code_uncommitted, code_digest) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)")
            .bind(r.id.to_string())
            .bind(r.action_id.map(|i| i.to_string()))
            .bind(&repo)
            .bind(r.task_id.map(|t| t.to_string()))
            .bind(r.kind.as_str())
            .bind(&r.name)
            .bind(&r.command)
            .bind(&r.sha256)
            .bind(&r.folder)
            .bind(r.status.as_str())
            .bind(&r.head_commit)
            .bind(r.uncommitted)
            .bind(&r.started_by)
            .bind(ts(r.started_at))
            .bind(code.map(|c| &c.commit))
            .bind(code.map(|c| c.uncommitted))
            .bind(code.map(|c| &c.digest))
            .execute(&mut *tx)
            .await?;
        sqlx::query("DELETE FROM repo_action_runs WHERE repository_id=?1 AND status<>'running' AND proof_at IS NULL AND id NOT IN (SELECT id FROM repo_action_runs WHERE repository_id=?1 ORDER BY started_at DESC, id DESC LIMIT ?2)")
            .bind(&repo)
            .bind(KEEP_RUNS)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(())
    }

    pub async fn finish_run(
        &self,
        run_id: Uuid,
        end: &RunEnd,
        now: DateTime<Utc>,
    ) -> KitResult<()> {
        let n = sqlx::query("UPDATE repo_action_runs SET status=?, exit_code=?, output=?, output_cut=?, error=?, tree_digest=?, tests_passed=?, tests_failed=?, tests_skipped=?, code_digest=CASE WHEN ? THEN code_digest END, finished_at=? WHERE id=? AND status='running'")
            .bind(end.status.as_str())
            .bind(end.exit_code)
            .bind(&end.output)
            .bind(end.output_cut)
            .bind(&end.error)
            .bind(&end.tree_digest)
            .bind(end.counts.map(|c| c.passed))
            .bind(end.counts.map(|c| c.failed))
            .bind(end.counts.map(|c| c.skipped))
            .bind(end.code_kept)
            .bind(ts(now))
            .bind(run_id.to_string())
            .execute(&self.pool)
            .await?
            .rows_affected();
        if n == 0 {
            return Err(ProjectKitError::Conflict(format!(
                "run {run_id} is not running"
            )));
        }
        Ok(())
    }

    pub async fn run(&self, run_id: Uuid) -> KitResult<ActionRun> {
        let row = sqlx::query("SELECT * FROM repo_action_runs WHERE id=?")
            .bind(run_id.to_string())
            .fetch_optional(&self.pool)
            .await?
            .ok_or_else(|| ProjectKitError::NotFound(run_id.to_string()))?;
        run(&row)
    }

    /// Newest first, without their output (it can be long; see [`Self::run`]);
    /// of one task's folder only when `task` is given.
    pub async fn runs(
        &self,
        repo: RepositoryId,
        task: Option<TaskId>,
        limit: u32,
    ) -> KitResult<Vec<ActionRun>> {
        sqlx::query("SELECT id, action_id, repository_id, task_id, kind, name, command, sha256, folder, status, exit_code, '' AS output, output_cut, error, head_commit, tree_digest, uncommitted, started_by, started_at, finished_at, proof_criterion FROM repo_action_runs WHERE repository_id=?1 AND (?2 IS NULL OR task_id=?2) ORDER BY started_at DESC, id DESC LIMIT ?3")
            .bind(repo.to_string())
            .bind(task.map(|t| t.to_string()))
            .bind(limit)
            .fetch_all(&self.pool)
            .await?
            .iter()
            .map(run)
            .collect()
    }

    /// Runs recorded as running, in every repository.
    pub async fn running(&self) -> KitResult<Vec<Uuid>> {
        sqlx::query_scalar::<_, String>("SELECT id FROM repo_action_runs WHERE status='running'")
            .fetch_all(&self.pool)
            .await?
            .iter()
            .map(|s| id(s, "run id"))
            .collect()
    }

    pub async fn mark_proof(
        &self,
        run_id: Uuid,
        criterion: u32,
        now: DateTime<Utc>,
    ) -> KitResult<()> {
        sqlx::query("UPDATE repo_action_runs SET proof_criterion=?, proof_at=? WHERE id=?")
            .bind(criterion)
            .bind(ts(now))
            .bind(run_id.to_string())
            .execute(&self.pool)
            .await?;
        Ok(())
    }
}
