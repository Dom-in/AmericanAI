//! Persistence: settings and poll state here, history and leases in
//! [`history`], rebase-task claims in [`tasks`]. All SQL is constant text.

pub(crate) mod branches;
pub(crate) mod cleanup;
pub(crate) mod history;
pub(crate) mod tasks;

use crate::error::{SyncError, SyncResult};
use crate::model::{ActorRecord, PollState, RemoteMode, RepoSyncSettings, UpdateStrategy};
use aai_git::RepositoryId;
use aai_storage::{parse_ts, ts};
use chrono::{DateTime, Utc};
use sqlx::sqlite::SqliteRow;
use sqlx::{Row, SqlitePool};
use std::str::FromStr;

#[derive(Clone)]
pub(crate) struct Store {
    pub(crate) pool: SqlitePool,
}

const SETTINGS_COLS: &str = "repository_id, selected_for_agents, keep_up_to_date, work_branch, mode, upstream_remote, upstream_url, interval_seconds, strategy, allow_new_branches, branch_pattern, updated_by_user, updated_by_session, updated_at";

const STATE_COLS: &str = "last_checked_at, last_seen_sha, last_synced_sha, last_synced_at, next_check_at, consecutive_failures, auth_failures, last_error, stopped_at, stopped_reason";

pub(crate) fn opt_ts(v: Option<String>) -> SyncResult<Option<DateTime<Utc>>> {
    Ok(v.as_deref().map(parse_ts).transpose()?)
}

pub(crate) fn parse_id<T: FromStr>(entity: &str, s: &str) -> SyncResult<T> {
    T::from_str(s).map_err(|_| {
        SyncError::Storage(aai_storage::StorageError::Corrupt(format!(
            "{entity} id {s:?}"
        )))
    })
}

fn mode_str(m: &RemoteMode) -> &'static str {
    match m {
        RemoteMode::Direct => "direct",
        RemoteMode::Fork { .. } => "fork",
    }
}

fn count(v: i64) -> u32 {
    u32::try_from(v.max(0)).unwrap_or(u32::MAX)
}

impl Store {
    pub(crate) fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    pub(crate) async fn settings(&self, repo: RepositoryId) -> SyncResult<RepoSyncSettings> {
        let row = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {SETTINGS_COLS} FROM repo_sync_settings WHERE repository_id=?"
        )))
        .bind(repo.to_string())
        .fetch_optional(&self.pool)
        .await?;
        match row {
            Some(r) => settings_row(&r),
            None => Ok(RepoSyncSettings::defaults(repo)),
        }
    }

    /// Repositories with "Keep up to date" ticked, polling not stopped, and
    /// a check due at `now`, oldest due first, at most `limit`.
    pub(crate) async fn due(
        &self,
        now: DateTime<Utc>,
        limit: u32,
    ) -> SyncResult<Vec<RepositoryId>> {
        let rows: Vec<String> = sqlx::query_scalar(
            "SELECT s.repository_id FROM repo_sync_settings s
             LEFT JOIN repo_sync_state st ON st.repository_id = s.repository_id
             WHERE s.keep_up_to_date = 1 AND s.selected_for_agents = 1
               AND (st.stopped_at IS NULL)
               AND (st.next_check_at IS NULL OR st.next_check_at <= ?)
             ORDER BY COALESCE(st.next_check_at, '') LIMIT ?",
        )
        .bind(ts(now))
        .bind(i64::from(limit))
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(|s| parse_id("repository", s)).collect()
    }

    /// Save settings. When polling had stopped itself, a person saving
    /// settings resumes it; returns whether that happened.
    pub(crate) async fn save_settings(
        &self,
        s: &RepoSyncSettings,
        actor: &ActorRecord,
        at: DateTime<Utc>,
    ) -> SyncResult<bool> {
        let (upstream_remote, upstream_url) = match &s.mode {
            RemoteMode::Direct => (None, None),
            RemoteMode::Fork {
                upstream_remote,
                upstream_url,
            } => (Some(upstream_remote.clone()), upstream_url.clone()),
        };
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "INSERT INTO repo_sync_settings ({SETTINGS_COLS}) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?)
             ON CONFLICT (repository_id) DO UPDATE SET selected_for_agents=excluded.selected_for_agents,
               keep_up_to_date=excluded.keep_up_to_date, work_branch=excluded.work_branch,
               mode=excluded.mode, upstream_remote=excluded.upstream_remote, upstream_url=excluded.upstream_url,
               interval_seconds=excluded.interval_seconds, strategy=excluded.strategy,
               allow_new_branches=excluded.allow_new_branches, branch_pattern=excluded.branch_pattern,
               updated_by_user=excluded.updated_by_user, updated_by_session=excluded.updated_by_session,
               updated_at=excluded.updated_at"
        )))
        .bind(s.repository_id.to_string())
        .bind(s.selected_for_agents)
        .bind(s.keep_up_to_date)
        .bind(&s.work_branch)
        .bind(mode_str(&s.mode))
        .bind(upstream_remote)
        .bind(upstream_url)
        .bind(i64::from(s.interval_seconds))
        .bind(s.strategy.as_str())
        .bind(s.allow_new_branches)
        .bind(&s.branch_pattern)
        .bind(&actor.user)
        .bind(&actor.session)
        .bind(ts(at))
        .execute(&mut *tx)
        .await?;
        let resumed = sqlx::query(
            "UPDATE repo_sync_state SET stopped_at=NULL, stopped_reason=NULL, auth_failures=0,
               consecutive_failures=0, next_check_at=NULL WHERE repository_id=? AND stopped_at IS NOT NULL",
        )
        .bind(s.repository_id.to_string())
        .execute(&mut *tx)
        .await?
        .rows_affected()
            > 0;
        tx.commit().await?;
        Ok(resumed)
    }

    pub(crate) async fn state(&self, repo: RepositoryId) -> SyncResult<PollState> {
        let row = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {STATE_COLS} FROM repo_sync_state WHERE repository_id=?"
        )))
        .bind(repo.to_string())
        .fetch_optional(&self.pool)
        .await?;
        let Some(r) = row else {
            return Ok(PollState::default());
        };
        Ok(PollState {
            last_checked_at: opt_ts(r.try_get("last_checked_at")?)?,
            last_seen_sha: r.try_get("last_seen_sha")?,
            last_synced_sha: r.try_get("last_synced_sha")?,
            last_synced_at: opt_ts(r.try_get("last_synced_at")?)?,
            next_check_at: opt_ts(r.try_get("next_check_at")?)?,
            consecutive_failures: count(r.try_get("consecutive_failures")?),
            auth_failures: count(r.try_get("auth_failures")?),
            last_error: r.try_get("last_error")?,
            stopped_at: opt_ts(r.try_get("stopped_at")?)?,
            stopped_reason: r.try_get("stopped_reason")?,
        })
    }

    pub(crate) async fn put_state(&self, repo: RepositoryId, s: &PollState) -> SyncResult<()> {
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "INSERT INTO repo_sync_state (repository_id, {STATE_COLS}) VALUES (?,?,?,?,?,?,?,?,?,?,?)
             ON CONFLICT (repository_id) DO UPDATE SET last_checked_at=excluded.last_checked_at,
               last_seen_sha=excluded.last_seen_sha, last_synced_sha=excluded.last_synced_sha,
               last_synced_at=excluded.last_synced_at, next_check_at=excluded.next_check_at,
               consecutive_failures=excluded.consecutive_failures, auth_failures=excluded.auth_failures,
               last_error=excluded.last_error, stopped_at=excluded.stopped_at,
               stopped_reason=excluded.stopped_reason"
        )))
        .bind(repo.to_string())
        .bind(s.last_checked_at.map(ts))
        .bind(&s.last_seen_sha)
        .bind(&s.last_synced_sha)
        .bind(s.last_synced_at.map(ts))
        .bind(s.next_check_at.map(ts))
        .bind(i64::from(s.consecutive_failures))
        .bind(i64::from(s.auth_failures))
        .bind(&s.last_error)
        .bind(s.stopped_at.map(ts))
        .bind(&s.stopped_reason)
        .execute(&self.pool)
        .await?;
        Ok(())
    }
}

fn settings_row(r: &SqliteRow) -> SyncResult<RepoSyncSettings> {
    let id: String = r.try_get("repository_id")?;
    let interval: i64 = r.try_get("interval_seconds")?;
    let strategy: String = r.try_get("strategy")?;
    let mode: String = r.try_get("mode")?;
    let upstream_remote: Option<String> = r.try_get("upstream_remote")?;
    let mode = match (mode.as_str(), upstream_remote) {
        ("direct", _) => RemoteMode::Direct,
        ("fork", Some(upstream_remote)) => RemoteMode::Fork {
            upstream_remote,
            upstream_url: r.try_get("upstream_url")?,
        },
        (other, _) => return Err(SyncError::invalid(format!("stored mode {other:?}"))),
    };
    Ok(RepoSyncSettings {
        repository_id: parse_id("repository", &id)?,
        selected_for_agents: r.try_get("selected_for_agents")?,
        keep_up_to_date: r.try_get("keep_up_to_date")?,
        work_branch: r.try_get("work_branch")?,
        mode,
        allow_new_branches: r.try_get("allow_new_branches")?,
        branch_pattern: r.try_get("branch_pattern")?,
        interval_seconds: u32::try_from(interval).map_err(|_| {
            SyncError::invalid(format!("stored interval {interval} is out of range"))
        })?,
        strategy: UpdateStrategy::parse(&strategy)?,
        updated_by: Some(ActorRecord {
            user: r.try_get("updated_by_user")?,
            session: r.try_get("updated_by_session")?,
        }),
        updated_at: opt_ts(r.try_get("updated_at")?)?,
    })
}
