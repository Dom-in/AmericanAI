//! Database size, retention and compaction.
//!
//! Read side: the database's page counts and the space each table takes
//! (SQLite's `dbstat` table). Write side, each only on an explicit call the
//! owner made: deleting old run transcripts and tool-call logs of finished
//! runs, and compacting the file (`VACUUM`).
//!
//! The audit trail (`security_audit`, `security_audit_segments`) is never
//! touched here: it is hash-chained and its tables refuse deletes. It can
//! only be archived, with its chain intact, through the audit service.

use crate::{StorageError, ts};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;

/// Page counts of the database file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct DbSize {
    pub page_size: u64,
    pub page_count: u64,
    /// Pages that are free inside the file; `VACUUM` gives them back.
    pub free_pages: u64,
}

impl DbSize {
    pub fn bytes(&self) -> u64 {
        self.page_size * self.page_count
    }

    pub fn free_bytes(&self) -> u64 {
        self.page_size * self.free_pages
    }
}

/// One table with its indexes, as stored in the file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TableSize {
    pub table: String,
    pub bytes: u64,
    pub rows: u64,
}

/// What a retention rule removes. Only rows of finished runs are ever
/// removed; the run itself (status, objective, report, costs) is kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RetentionKind {
    /// The conversation of a run (`run_messages`).
    Transcripts,
    /// The record of each tool call with its output (`tool_executions`).
    RunLogs,
}

impl RetentionKind {
    pub const ALL: [RetentionKind; 2] = [RetentionKind::Transcripts, RetentionKind::RunLogs];

    pub fn table(self) -> &'static str {
        match self {
            RetentionKind::Transcripts => "run_messages",
            RetentionKind::RunLogs => "tool_executions",
        }
    }
}

/// Rows a retention rule would remove (or removed).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct RetentionCount {
    pub kind: RetentionKind,
    pub rows: u64,
    /// Finished runs the rows belong to.
    pub runs: u64,
}

/// Page counts of the database.
pub async fn db_size(pool: &SqlitePool) -> Result<DbSize, StorageError> {
    let page_size: i64 = sqlx::query_scalar("PRAGMA page_size")
        .fetch_one(pool)
        .await?;
    let page_count: i64 = sqlx::query_scalar("PRAGMA page_count")
        .fetch_one(pool)
        .await?;
    let free_pages: i64 = sqlx::query_scalar("PRAGMA freelist_count")
        .fetch_one(pool)
        .await?;
    Ok(DbSize {
        page_size: page_size.max(0) as u64,
        page_count: page_count.max(0) as u64,
        free_pages: free_pages.max(0) as u64,
    })
}

/// The `limit` largest tables, indexes counted with their table, largest
/// first. Row counts are exact (`COUNT(*)` of each listed table).
pub async fn largest_tables(
    pool: &SqlitePool,
    limit: usize,
) -> Result<Vec<TableSize>, StorageError> {
    let rows: Vec<(String, i64)> = sqlx::query_as(
        "SELECT COALESCE(m.tbl_name, s.name) AS tbl, SUM(s.pgsize) AS bytes
         FROM dbstat s LEFT JOIN sqlite_schema m ON m.name = s.name
         GROUP BY tbl ORDER BY bytes DESC, tbl LIMIT ?",
    )
    .bind(limit as i64)
    .fetch_all(pool)
    .await?;
    let mut out = Vec::with_capacity(rows.len());
    for (table, bytes) in rows {
        let count: i64 = if table.starts_with("sqlite_") {
            0
        } else {
            // The name comes from sqlite_schema, not from input, and is quoted.
            sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
                "SELECT COUNT(*) FROM \"{}\"",
                table.replace('"', "\"\"")
            )))
            .fetch_one(pool)
            .await?
        };
        out.push(TableSize {
            table,
            bytes: bytes.max(0) as u64,
            rows: count.max(0) as u64,
        });
    }
    Ok(out)
}

// Rows of runs finished before the cutoff. Open runs (working, waiting,
// paused) have no `finished_at` and are never included. One fixed
// statement per kind: no SQL is built from values.
const COUNT_TRANSCRIPTS: &str = "SELECT COUNT(*), COUNT(DISTINCT run_id) FROM run_messages
     WHERE run_id IN (SELECT id FROM agent_runs WHERE finished_at IS NOT NULL AND finished_at < ?)";
const COUNT_RUN_LOGS: &str = "SELECT COUNT(*), COUNT(DISTINCT run_id) FROM tool_executions
     WHERE run_id IN (SELECT id FROM agent_runs WHERE finished_at IS NOT NULL AND finished_at < ?)";
const DELETE_TRANSCRIPTS: &str = "DELETE FROM run_messages
     WHERE run_id IN (SELECT id FROM agent_runs WHERE finished_at IS NOT NULL AND finished_at < ?)";
const DELETE_RUN_LOGS: &str = "DELETE FROM tool_executions
     WHERE run_id IN (SELECT id FROM agent_runs WHERE finished_at IS NOT NULL AND finished_at < ?)";

fn count_sql(kind: RetentionKind) -> &'static str {
    match kind {
        RetentionKind::Transcripts => COUNT_TRANSCRIPTS,
        RetentionKind::RunLogs => COUNT_RUN_LOGS,
    }
}

fn delete_sql(kind: RetentionKind) -> &'static str {
    match kind {
        RetentionKind::Transcripts => DELETE_TRANSCRIPTS,
        RetentionKind::RunLogs => DELETE_RUN_LOGS,
    }
}

/// How many rows of `kind` belong to runs finished before `cutoff`.
pub async fn retention_count(
    pool: &SqlitePool,
    kind: RetentionKind,
    cutoff: DateTime<Utc>,
) -> Result<RetentionCount, StorageError> {
    let (rows, runs): (i64, i64) = sqlx::query_as(count_sql(kind))
        .bind(ts(cutoff))
        .fetch_one(pool)
        .await?;
    Ok(RetentionCount {
        kind,
        rows: rows.max(0) as u64,
        runs: runs.max(0) as u64,
    })
}

/// Delete the rows of `kind` that belong to runs finished before `cutoff`.
/// Returns what was removed. Callers authorise and audit first.
pub async fn retention_delete(
    pool: &SqlitePool,
    kind: RetentionKind,
    cutoff: DateTime<Utc>,
) -> Result<RetentionCount, StorageError> {
    let mut tx = crate::begin_write(pool).await?;
    let (rows, runs): (i64, i64) = sqlx::query_as(count_sql(kind))
        .bind(ts(cutoff))
        .fetch_one(&mut *tx)
        .await?;
    sqlx::query(delete_sql(kind))
        .bind(ts(cutoff))
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(RetentionCount {
        kind,
        rows: rows.max(0) as u64,
        runs: runs.max(0) as u64,
    })
}

/// Rebuild the database file without its free pages (`VACUUM`), then fold
/// the write-ahead log back into it. Callers make sure nothing is running.
pub async fn vacuum(pool: &SqlitePool) -> Result<(), StorageError> {
    let mut conn = pool.acquire().await?;
    sqlx::query("VACUUM").execute(&mut *conn).await?;
    // A no-op for databases without a write-ahead log.
    sqlx::query("PRAGMA wal_checkpoint(TRUNCATE)")
        .execute(&mut *conn)
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Db;
    use chrono::Duration;

    async fn run(pool: &SqlitePool, id: &str, finished: Option<DateTime<Utc>>, messages: usize) {
        let now = ts(Utc::now());
        sqlx::query(
            "INSERT INTO agent_runs (id, employee_id, status, objective, state, created_at, updated_at, finished_at)
             VALUES (?, 'e', 'completed', 'o', '{}', ?, ?, ?)",
        )
        .bind(id)
        .bind(&now)
        .bind(&now)
        .bind(finished.map(ts))
        .execute(pool)
        .await
        .unwrap();
        for seq in 0..messages {
            sqlx::query(
                "INSERT INTO run_messages (run_id, seq, message, at) VALUES (?, ?, 'm', ?)",
            )
            .bind(id)
            .bind(seq as i64)
            .bind(&now)
            .execute(pool)
            .await
            .unwrap();
        }
        sqlx::query(
            "INSERT INTO tool_executions (run_id, call_id, tool, arguments, effect, status, started_at)
             VALUES (?, 'c1', 'fs_read', '{}', 'read', 'succeeded', ?)",
        )
        .bind(id)
        .bind(&now)
        .execute(pool)
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn retention_removes_only_rows_of_runs_finished_before_the_cutoff() {
        let db = Db::open_in_memory().await.unwrap();
        let pool = db.pool();
        let now = Utc::now();
        run(pool, "old", Some(now - Duration::days(100)), 3).await;
        run(pool, "recent", Some(now - Duration::days(5)), 2).await;
        run(pool, "open", None, 4).await;
        let cutoff = now - Duration::days(90);

        let preview = retention_count(pool, RetentionKind::Transcripts, cutoff)
            .await
            .unwrap();
        assert_eq!((preview.rows, preview.runs), (3, 1));
        let removed = retention_delete(pool, RetentionKind::Transcripts, cutoff)
            .await
            .unwrap();
        assert_eq!(removed, preview);
        let left: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM run_messages")
            .fetch_one(pool)
            .await
            .unwrap();
        assert_eq!(left, 6, "recent and open runs keep their transcripts");
        let runs: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM agent_runs")
            .fetch_one(pool)
            .await
            .unwrap();
        assert_eq!(runs, 3, "the runs themselves are kept");
        // Tool logs are a separate rule, untouched by the transcript one.
        let logs = retention_count(pool, RetentionKind::RunLogs, cutoff)
            .await
            .unwrap();
        assert_eq!((logs.rows, logs.runs), (1, 1));
        retention_delete(pool, RetentionKind::RunLogs, cutoff)
            .await
            .unwrap();
        let logs_left: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM tool_executions")
            .fetch_one(pool)
            .await
            .unwrap();
        assert_eq!(logs_left, 2);
    }

    #[tokio::test]
    async fn sizes_are_read_and_vacuum_runs() {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("t.db")).await.unwrap();
        let pool = db.pool();
        let now = Utc::now();
        run(pool, "old", Some(now - Duration::days(400)), 500).await;
        let before = db_size(pool).await.unwrap();
        assert!(before.bytes() > 0 && before.page_size > 0);
        assert_eq!(largest_tables(pool, 5).await.unwrap().len(), 5);
        let tables = largest_tables(pool, 10_000).await.unwrap();
        assert!(tables.windows(2).all(|w| w[0].bytes >= w[1].bytes));
        let messages = tables.iter().find(|t| t.table == "run_messages");
        assert_eq!(messages.map(|t| t.rows), Some(500), "{tables:?}");
        retention_delete(pool, RetentionKind::Transcripts, now)
            .await
            .unwrap();
        vacuum(pool).await.unwrap();
        let after = db_size(pool).await.unwrap();
        assert_eq!(after.free_pages, 0);
        assert!(after.page_count <= before.page_count);
    }
}
