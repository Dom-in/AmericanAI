//! Durable records: the history of backup attempts and the log of
//! backup / restore / prune / export activity (tables `backup_history` and
//! `backup_log`, migration `0020_backup.sql`).

use aai_storage::{parse_ts, ts};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::{Row, SqlitePool};
use std::path::PathBuf;

use crate::error::{BackupError, BackupResult};
use crate::manifest::BackupKind;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BackupStatus {
    Completed,
    Failed,
    Cancelled,
}

impl BackupStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Completed => "completed",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
        }
    }

    fn parse(s: &str) -> Option<Self> {
        match s {
            "completed" => Some(Self::Completed),
            "failed" => Some(Self::Failed),
            "cancelled" => Some(Self::Cancelled),
            _ => None,
        }
    }
}

/// One finished backup attempt.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BackupRecord {
    pub id: String,
    pub kind: BackupKind,
    pub status: BackupStatus,
    pub path: Option<PathBuf>,
    pub size_bytes: Option<u64>,
    pub archive_sha256: Option<String>,
    pub encrypted: bool,
    pub verified_at: Option<DateTime<Utc>>,
    pub started_at: DateTime<Utc>,
    pub finished_at: DateTime<Utc>,
    pub error: Option<String>,
    /// Counts, totals and warnings of the attempt.
    pub summary: serde_json::Value,
    pub pruned_at: Option<DateTime<Utc>>,
}

/// What happened, for [`BackupLogEntry::kind`] and [`crate::service::BackupEvent`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BackupEventKind {
    BackupStarted,
    BackupCompleted,
    BackupFailed,
    BackupCancelled,
    BackupVerified,
    RestorePlanned,
    RestoreStaged,
    RestoreStagingFailed,
    RestoreCancelled,
    RestoreApplied,
    PruneCompleted,
    ScheduleChanged,
    ExportCompleted,
    ImportCompleted,
    ImportFailed,
}

impl BackupEventKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::BackupStarted => "backup_started",
            Self::BackupCompleted => "backup_completed",
            Self::BackupFailed => "backup_failed",
            Self::BackupCancelled => "backup_cancelled",
            Self::BackupVerified => "backup_verified",
            Self::RestorePlanned => "restore_planned",
            Self::RestoreStaged => "restore_staged",
            Self::RestoreStagingFailed => "restore_staging_failed",
            Self::RestoreCancelled => "restore_cancelled",
            Self::RestoreApplied => "restore_applied",
            Self::PruneCompleted => "prune_completed",
            Self::ScheduleChanged => "schedule_changed",
            Self::ExportCompleted => "export_completed",
            Self::ImportCompleted => "import_completed",
            Self::ImportFailed => "import_failed",
        }
    }
}

/// One line of the backup activity log.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BackupLogEntry {
    pub id: String,
    pub at: DateTime<Utc>,
    /// One of [`BackupEventKind::as_str`].
    pub kind: String,
    pub summary: String,
    pub payload: serde_json::Value,
}

#[derive(Clone)]
pub(crate) struct HistoryRepo {
    pool: SqlitePool,
}

impl HistoryRepo {
    pub(crate) fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    pub(crate) async fn insert(&self, r: &BackupRecord) -> BackupResult<()> {
        sqlx::query(
            "INSERT INTO backup_history
                (id, kind, status, path, size_bytes, archive_sha256, encrypted, verified_at, started_at, finished_at, error, summary, pruned_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&r.id)
        .bind(r.kind.as_str())
        .bind(r.status.as_str())
        .bind(r.path.as_ref().map(|p| p.to_string_lossy().into_owned()))
        .bind(r.size_bytes.map(|s| s as i64))
        .bind(&r.archive_sha256)
        .bind(r.encrypted)
        .bind(r.verified_at.map(ts))
        .bind(ts(r.started_at))
        .bind(ts(r.finished_at))
        .bind(&r.error)
        .bind(serde_json::to_string(&r.summary)?)
        .bind(r.pruned_at.map(ts))
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Most recent attempts first.
    pub(crate) async fn list(&self, limit: i64) -> BackupResult<Vec<BackupRecord>> {
        let rows =
            sqlx::query("SELECT * FROM backup_history ORDER BY finished_at DESC, id DESC LIMIT ?")
                .bind(limit.clamp(1, 1000))
                .fetch_all(&self.pool)
                .await?;
        rows.iter().map(record_from_row).collect()
    }

    /// Completion time of the most recent successful backup of `kind`.
    pub(crate) async fn last_success(
        &self,
        kind: BackupKind,
    ) -> BackupResult<Option<DateTime<Utc>>> {
        let row: Option<(String,)> =
            sqlx::query_as("SELECT finished_at FROM backup_history WHERE kind = ? AND status = 'completed' ORDER BY finished_at DESC LIMIT 1")
                .bind(kind.as_str())
                .fetch_optional(&self.pool)
                .await?;
        Ok(row.map(|(at,)| parse_ts(&at)).transpose()?)
    }

    pub(crate) async fn mark_verified(&self, id: &str, at: DateTime<Utc>) -> BackupResult<()> {
        sqlx::query("UPDATE backup_history SET verified_at = ? WHERE id = ?")
            .bind(ts(at))
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub(crate) async fn mark_pruned(&self, id: &str, at: DateTime<Utc>) -> BackupResult<()> {
        sqlx::query("UPDATE backup_history SET pruned_at = ? WHERE id = ?")
            .bind(ts(at))
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub(crate) async fn log(&self, entry: &BackupLogEntry) -> BackupResult<()> {
        sqlx::query(
            "INSERT INTO backup_log (id, at, kind, summary, payload) VALUES (?, ?, ?, ?, ?)",
        )
        .bind(&entry.id)
        .bind(ts(entry.at))
        .bind(&entry.kind)
        .bind(&entry.summary)
        .bind(serde_json::to_string(&entry.payload)?)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Most recent log entries first.
    pub(crate) async fn recent_log(&self, limit: i64) -> BackupResult<Vec<BackupLogEntry>> {
        let rows = sqlx::query(
            "SELECT id, at, kind, summary, payload FROM backup_log ORDER BY seq DESC LIMIT ?",
        )
        .bind(limit.clamp(1, 1000))
        .fetch_all(&self.pool)
        .await?;
        rows.iter()
            .map(|r| {
                Ok(BackupLogEntry {
                    id: r.try_get("id")?,
                    at: parse_ts(r.try_get("at")?)?,
                    kind: r.try_get("kind")?,
                    summary: r.try_get("summary")?,
                    payload: serde_json::from_str(r.try_get("payload")?)?,
                })
            })
            .collect()
    }
}

fn record_from_row(r: &sqlx::sqlite::SqliteRow) -> BackupResult<BackupRecord> {
    let corrupt = |what: &str, value: &str| {
        BackupError::Storage(aai_storage::StorageError::Corrupt(format!(
            "backup_history {what} {value:?}"
        )))
    };
    let kind: String = r.try_get("kind")?;
    let status: String = r.try_get("status")?;
    let opt_ts = |column: &str| -> BackupResult<Option<DateTime<Utc>>> {
        let value: Option<String> = r.try_get(column)?;
        Ok(value.map(|v| parse_ts(&v)).transpose()?)
    };
    Ok(BackupRecord {
        id: r.try_get("id")?,
        kind: BackupKind::parse(&kind).ok_or_else(|| corrupt("kind", &kind))?,
        status: BackupStatus::parse(&status).ok_or_else(|| corrupt("status", &status))?,
        path: r.try_get::<Option<String>, _>("path")?.map(PathBuf::from),
        size_bytes: r
            .try_get::<Option<i64>, _>("size_bytes")?
            .map(|s| s.max(0) as u64),
        archive_sha256: r.try_get("archive_sha256")?,
        encrypted: r.try_get("encrypted")?,
        verified_at: opt_ts("verified_at")?,
        started_at: parse_ts(r.try_get("started_at")?)?,
        finished_at: parse_ts(r.try_get("finished_at")?)?,
        error: r.try_get("error")?,
        summary: serde_json::from_str(r.try_get("summary")?)?,
        pruned_at: opt_ts("pruned_at")?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(id: &str, kind: BackupKind, status: BackupStatus, finished: &str) -> BackupRecord {
        BackupRecord {
            id: id.into(),
            kind,
            status,
            path: Some(PathBuf::from("C:/backups/a.aaibak")),
            size_bytes: Some(42),
            archive_sha256: Some("ab".repeat(32)),
            encrypted: true,
            verified_at: None,
            started_at: finished.parse().unwrap(),
            finished_at: finished.parse().unwrap(),
            error: (status == BackupStatus::Failed).then(|| "disk full".to_string()),
            summary: serde_json::json!({"files": 3}),
            pruned_at: None,
        }
    }

    #[tokio::test]
    async fn history_roundtrips_and_reports_last_success_per_kind() {
        let db = aai_storage::Db::open_in_memory().await.unwrap();
        let repo = HistoryRepo::new(db.pool().clone());
        let a = record(
            "a",
            BackupKind::Scheduled,
            BackupStatus::Completed,
            "2026-05-01T00:00:00Z",
        );
        let b = record(
            "b",
            BackupKind::Scheduled,
            BackupStatus::Failed,
            "2026-05-02T00:00:00Z",
        );
        let c = record(
            "c",
            BackupKind::Manual,
            BackupStatus::Completed,
            "2026-05-03T00:00:00Z",
        );
        for r in [&a, &b, &c] {
            repo.insert(r).await.unwrap();
        }
        let listed = repo.list(10).await.unwrap();
        assert_eq!(
            listed.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(),
            vec!["c", "b", "a"]
        );
        assert_eq!(listed[2], a);
        assert_eq!(listed[1].error.as_deref(), Some("disk full"));
        assert_eq!(
            repo.last_success(BackupKind::Scheduled).await.unwrap(),
            Some(a.finished_at),
            "a failed attempt is not a success"
        );
        assert_eq!(repo.last_success(BackupKind::Safety).await.unwrap(), None);

        let at: DateTime<Utc> = "2026-05-04T00:00:00Z".parse().unwrap();
        repo.mark_verified("a", at).await.unwrap();
        repo.mark_pruned("a", at).await.unwrap();
        let again = repo.list(10).await.unwrap();
        assert_eq!(again[2].verified_at, Some(at));
        assert_eq!(again[2].pruned_at, Some(at));
    }

    #[tokio::test]
    async fn log_is_append_only_and_newest_first() {
        let db = aai_storage::Db::open_in_memory().await.unwrap();
        let repo = HistoryRepo::new(db.pool().clone());
        for (i, kind) in [
            BackupEventKind::BackupStarted,
            BackupEventKind::BackupCompleted,
        ]
        .into_iter()
        .enumerate()
        {
            repo.log(&BackupLogEntry {
                id: format!("e{i}"),
                at: aai_core::now(),
                kind: kind.as_str().into(),
                summary: format!("event {i}"),
                payload: serde_json::json!({"i": i}),
            })
            .await
            .unwrap();
        }
        let log = repo.recent_log(10).await.unwrap();
        assert_eq!(log.len(), 2);
        assert_eq!(log[0].kind, "backup_completed");
        assert_eq!(log[1].payload["i"], 0);
    }
}
