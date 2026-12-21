//! When each tracked pull request is due to be looked at (`git_pr_checks`,
//! migration 0093).

use aai_core::id::TaskId;
use aai_core::{CoreError, CoreResult};
use aai_git::TraceId;
use aai_storage::sqlx::{self, Row, SqlitePool};
use aai_storage::{StorageError, ts};
use chrono::{DateTime, Duration, Utc};

/// The longest pause between checks of a pull request that keeps failing.
const MAX_BACKOFF_MINUTES: i64 = 60;

#[derive(Clone)]
pub(super) struct PrChecks {
    pool: SqlitePool,
}

/// A pull request to look at now.
pub(super) struct Due {
    pub trace: TraceId,
    pub repository: String,
}

fn storage(e: sqlx::Error) -> CoreError {
    StorageError::from(e).into()
}

/// 2, 4, 8 … minutes, capped.
pub(super) fn backoff(errors: u32) -> Duration {
    Duration::minutes((1i64 << errors.clamp(1, 10)).min(MAX_BACKOFF_MINUTES))
}

impl PrChecks {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    /// Unmerged pull requests of unfinished tasks whose project waits for
    /// the merge, longest overdue first. Branches of local-only repositories
    /// have no hosting service to ask.
    pub async fn due(&self, now: DateTime<Utc>, limit: u32) -> CoreResult<Vec<Due>> {
        let rows = sqlx::query(
            "SELECT t.id, t.repository_id
             FROM git_trace t
             JOIN tasks k ON k.id = t.task_id
             JOIN git_repositories r ON r.id = t.repository_id
             LEFT JOIN git_pr_checks c ON c.trace_id = t.id
             LEFT JOIN project_merge_rules m ON m.project_id = k.project_id
             WHERE t.pr_state IN ('open', 'draft_prepared', 'closed')
               AND r.account_id IS NOT NULL
               AND k.status NOT IN ('completed', 'cancelled')
               AND COALESCE(m.required, 1) = 1
               AND (c.next_check_at IS NULL OR c.next_check_at <= ?)
             ORDER BY c.next_check_at IS NOT NULL, c.next_check_at, t.id
             LIMIT ?",
        )
        .bind(ts(now))
        .bind(i64::from(limit))
        .fetch_all(&self.pool)
        .await
        .map_err(storage)?;
        rows.iter()
            .map(|r| {
                let id: String = r.try_get("id").map_err(storage)?;
                Ok(Due {
                    trace: id
                        .parse()
                        .map_err(|_| CoreError::Storage(format!("trace id {id:?}")))?,
                    repository: r.try_get("repository_id").map_err(storage)?,
                })
            })
            .collect()
    }

    /// The task's unmerged pull requests, due or not.
    pub async fn of_task(&self, task: TaskId) -> CoreResult<Vec<TraceId>> {
        let ids: Vec<String> = sqlx::query_scalar(
            "SELECT t.id FROM git_trace t JOIN git_repositories r ON r.id = t.repository_id
             WHERE t.task_id = ? AND r.account_id IS NOT NULL
               AND t.pr_state IN ('open', 'draft_prepared', 'closed')
             ORDER BY t.created_at LIMIT 20",
        )
        .bind(task.to_string())
        .fetch_all(&self.pool)
        .await
        .map_err(storage)?;
        ids.iter()
            .map(|id| {
                id.parse()
                    .map_err(|_| CoreError::Storage(format!("trace id {id:?}")))
            })
            .collect()
    }

    pub async fn succeeded(
        &self,
        trace: TraceId,
        now: DateTime<Utc>,
        next: DateTime<Utc>,
    ) -> CoreResult<()> {
        sqlx::query(
            "INSERT INTO git_pr_checks (trace_id, last_checked_at, next_check_at) VALUES (?,?,?)
             ON CONFLICT(trace_id) DO UPDATE SET last_checked_at=excluded.last_checked_at,
               next_check_at=excluded.next_check_at, consecutive_errors=0, last_error=NULL",
        )
        .bind(trace.to_string())
        .bind(ts(now))
        .bind(ts(next))
        .execute(&self.pool)
        .await
        .map_err(storage)?;
        Ok(())
    }

    /// Record a failed check. `retry_at` is the time the hosting service
    /// named (a rate limit); otherwise the wait doubles with every failure.
    pub async fn failed(
        &self,
        trace: TraceId,
        now: DateTime<Utc>,
        error: &str,
        retry_at: Option<DateTime<Utc>>,
    ) -> CoreResult<()> {
        let errors: i64 =
            sqlx::query_scalar("SELECT consecutive_errors FROM git_pr_checks WHERE trace_id=?")
                .bind(trace.to_string())
                .fetch_optional(&self.pool)
                .await
                .map_err(storage)?
                .unwrap_or(0)
                + 1;
        let next = retry_at
            .filter(|t| *t > now)
            .unwrap_or_else(|| now + backoff(u32::try_from(errors).unwrap_or(u32::MAX)));
        sqlx::query(
            "INSERT INTO git_pr_checks (trace_id, next_check_at, consecutive_errors, last_error) VALUES (?,?,?,?)
             ON CONFLICT(trace_id) DO UPDATE SET next_check_at=excluded.next_check_at,
               consecutive_errors=excluded.consecutive_errors, last_error=excluded.last_error",
        )
        .bind(trace.to_string())
        .bind(ts(next))
        .bind(errors)
        .bind(error)
        .execute(&self.pool)
        .await
        .map_err(storage)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_wait_doubles_up_to_an_hour() {
        let minutes: Vec<i64> = [1, 2, 3, 5, 6, 40, u32::MAX]
            .into_iter()
            .map(|n| backoff(n).num_minutes())
            .collect();
        assert_eq!(minutes, [2, 4, 8, 32, 60, 60, 60]);
    }
}
