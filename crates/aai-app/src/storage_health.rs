//! Storage health in Checkup: sizes and growth from saved measurements, the
//! largest tables, retention rules the owner may apply, and compaction.
//!
//! Nothing here deletes or compacts on its own. Measurements are taken when
//! the report is read and by a background sampler (at most one per
//! [`MIN_SAMPLE_GAP_MINUTES`]); they are saved in the settings table. A
//! retention rule is only a saved choice until the owner clicks "Delete
//! now", which is authorised and recorded in the audit trail before any row
//! goes. "Compact now" (`VACUUM`) is the same, and is refused with the reason
//! while employees or chat replies are working.
//!
//! The audit trail is never pruned here. It can be archived, with its hash
//! chain intact, on the Audit Log screen (`aai-security` audit segments).

use crate::AppCore;
use aai_checkup::storage::{self, DataFolder, DbReport, Growth, RetentionPreview, StorageSample};
use aai_core::{CoreError, CoreResult};
use aai_security::{Action, Actor, Resource};
use aai_storage::maintenance::{self, RetentionCount, RetentionKind};
use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::path::PathBuf;

const SETTING_SAMPLES: &str = "storage.samples";
const SETTING_RETENTION: &str = "storage.retention";

/// Measurements closer together than this are not saved.
pub const MIN_SAMPLE_GAP_MINUTES: i64 = 60;
/// Measurements kept (about three months at four a day).
pub const MAX_SAMPLES: usize = 400;
/// How often the background sampler measures.
const SAMPLE_EVERY: std::time::Duration = std::time::Duration::from_secs(6 * 3600);
/// The first background measurement, after start-up has settled.
const FIRST_SAMPLE_AFTER: std::time::Duration = std::time::Duration::from_secs(5 * 60);

/// Ages the owner can choose for a retention rule.
pub const RETENTION_CHOICES: [u32; 3] = [30, 90, 365];

/// The owner's retention choices. `None` keeps forever (the default).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RetentionSettings {
    pub transcripts_days: Option<u32>,
    pub run_logs_days: Option<u32>,
}

impl RetentionSettings {
    pub fn days(&self, kind: RetentionKind) -> Option<u32> {
        match kind {
            RetentionKind::Transcripts => self.transcripts_days,
            RetentionKind::RunLogs => self.run_logs_days,
        }
    }

    fn validate(&self) -> CoreResult<()> {
        for kind in RetentionKind::ALL {
            if let Some(d) = self.days(kind)
                && !RETENTION_CHOICES.contains(&d)
            {
                return Err(CoreError::Invalid(format!(
                    "a retention rule keeps 30, 90 or 365 days, or everything (got {d})"
                )));
            }
        }
        Ok(())
    }
}

/// Everything the Storage section of Checkup shows.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct StorageReport {
    pub measured_at: DateTime<Utc>,
    /// The database size and largest tables, or why they could not be read.
    pub database: Option<DbReport>,
    pub database_error: Option<String>,
    /// `None` for an in-memory database (no data folder to measure).
    pub data_folder: Option<DataFolder>,
    /// Saved measurements, oldest first.
    pub samples: Vec<StorageSample>,
    /// `None` until two measurements exist: "not enough data yet".
    pub growth: Option<Growth>,
    pub retention: RetentionSettings,
    pub retention_previews: Vec<RetentionPreview>,
    pub retention_error: Option<String>,
    /// Why "Compact now" would be refused right now; empty when it can run.
    pub compact_blockers: Vec<CompactBlocker>,
}

/// Something running that compaction waits for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CompactBlocker {
    /// Tasks with a worker right now.
    Work { count: usize },
    /// Chat replies being written.
    ChatReplies { count: usize },
}

impl CompactBlocker {
    fn describe(&self) -> String {
        match self {
            CompactBlocker::Work { count } => format!(
                "{count} task(s) are being worked on. Compact when they have finished or been stopped."
            ),
            CompactBlocker::ChatReplies { count } => {
                format!("{count} chat reply(ies) are being written.")
            }
        }
    }
}

/// What "Compact now" did.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct CompactOutcome {
    pub bytes_before: u64,
    pub bytes_after: u64,
}

impl AppCore {
    /// The data folder, when this instance has one on disk.
    fn measured_data_dir(&self) -> Option<PathBuf> {
        self.backups.as_ref().map(|_| self.data_dir.clone())
    }

    async fn storage_samples(&self) -> CoreResult<Vec<StorageSample>> {
        Ok(self
            .db
            .settings()
            .get::<Vec<StorageSample>>(SETTING_SAMPLES)
            .await?
            .unwrap_or_default())
    }

    /// The owner's saved retention choices.
    pub async fn storage_retention(&self) -> CoreResult<RetentionSettings> {
        Ok(self
            .db
            .settings()
            .get(SETTING_RETENTION)
            .await?
            .unwrap_or_default())
    }

    /// Measure now. Saved unless the last saved measurement is too recent.
    async fn storage_measure(&self) -> CoreResult<(Option<DataFolder>, u64)> {
        let db_bytes = maintenance::db_size(self.db.pool()).await?.bytes();
        let folder = match self.measured_data_dir() {
            None => None,
            Some(dir) => Some(
                tokio::task::spawn_blocking(move || {
                    storage::measure_data_folder(&dir, crate::backups::DB_FILE_NAME)
                })
                .await
                .map_err(|e| {
                    CoreError::Internal(format!("measuring the data folder failed: {e}"))
                })?,
            ),
        };
        let now = aai_core::now();
        let mut samples = self.storage_samples().await?;
        let due = samples
            .last()
            .is_none_or(|s| now - s.at >= Duration::minutes(MIN_SAMPLE_GAP_MINUTES));
        if due {
            samples.push(StorageSample {
                at: now,
                db_bytes,
                data_bytes: folder.as_ref().map(|f| f.total.bytes),
            });
            let extra = samples.len().saturating_sub(MAX_SAMPLES);
            samples.drain(..extra);
            self.db.settings().set(SETTING_SAMPLES, &samples).await?;
        }
        Ok((folder, db_bytes))
    }

    /// Why compacting would be refused now; empty when it can run.
    pub fn storage_compact_blockers(&self) -> Vec<CompactBlocker> {
        let mut out = Vec::new();
        let working = self.work_running().len();
        if working > 0 {
            out.push(CompactBlocker::Work { count: working });
        }
        let turns = self.active_turns();
        if turns > 0 {
            out.push(CompactBlocker::ChatReplies { count: turns });
        }
        out
    }

    /// Measure and report. Reading the report saves a measurement (see
    /// [`MIN_SAMPLE_GAP_MINUTES`]) and changes nothing else.
    pub async fn storage_report(&self) -> CoreResult<StorageReport> {
        let (data_folder, _) = self.storage_measure().await?;
        let now = aai_core::now();
        let (database, database_error) = match storage::database(self.db.pool()).await {
            Ok(d) => (Some(d), None),
            Err(e) => (None, Some(e.to_string())),
        };
        let samples = self.storage_samples().await?;
        let retention = self.storage_retention().await?;
        let keep: Vec<_> = RetentionKind::ALL
            .iter()
            .map(|&k| (k, retention.days(k)))
            .collect();
        let (retention_previews, retention_error) =
            match storage::retention_previews(self.db.pool(), &keep, now).await {
                Ok(p) => (p, None),
                Err(e) => (Vec::new(), Some(e.to_string())),
            };
        Ok(StorageReport {
            measured_at: now,
            database,
            database_error,
            data_folder,
            growth: storage::growth(&samples, now),
            samples,
            retention,
            retention_previews,
            retention_error,
            compact_blockers: self.storage_compact_blockers(),
        })
    }

    /// Save the owner's retention choices. Deletes nothing: rows go only
    /// with [`AppCore::storage_apply_retention`].
    pub async fn storage_set_retention(
        &self,
        actor: &Actor,
        settings: RetentionSettings,
    ) -> CoreResult<RetentionSettings> {
        self.require_storage_change(actor).await?;
        settings.validate()?;
        let before = self.storage_retention().await?;
        if before == settings {
            return Ok(settings);
        }
        self.security
            .require_and_record(
                actor,
                Action::SettingsChange,
                &Resource::App,
                json!({ "setting": SETTING_RETENTION, "before": before, "after": settings }),
            )
            .await?;
        self.db.settings().set(SETTING_RETENTION, &settings).await?;
        Ok(settings)
    }

    /// Delete now what the saved rule for `kind` removes: rows of runs that
    /// finished longer ago than the chosen age. Authorised and recorded
    /// (with the count it is about to remove) before anything is deleted.
    pub async fn storage_apply_retention(
        &self,
        actor: &Actor,
        kind: RetentionKind,
    ) -> CoreResult<RetentionCount> {
        self.require_storage_change(actor).await?;
        let Some(days) = self.storage_retention().await?.days(kind) else {
            return Err(CoreError::Invalid(
                "this rule keeps everything; choose an age first".into(),
            ));
        };
        let cutoff = aai_core::now() - Duration::days(days.into());
        let preview = maintenance::retention_count(self.db.pool(), kind, cutoff).await?;
        self.security
            .require_and_record(
                actor,
                Action::SettingsChange,
                &Resource::App,
                json!({
                    "change": "storage.retention.delete",
                    "kind": kind, "table": kind.table(), "keep_days": days,
                    "finished_before": cutoff, "rows": preview.rows, "runs": preview.runs,
                }),
            )
            .await?;
        Ok(maintenance::retention_delete(self.db.pool(), kind, cutoff).await?)
    }

    /// Compact the database (`VACUUM`) after the owner approved it, only
    /// while nothing is working; otherwise refused with the reason. Work and
    /// chat replies started meanwhile wait until it ends.
    pub async fn storage_compact(&self, actor: &Actor) -> CoreResult<CompactOutcome> {
        self.require_storage_change(actor).await?;
        // Taken before looking, so nothing starts between the look and the end.
        let _no_starts = self.work.starts.write().await;
        let blockers = self.storage_compact_blockers();
        if !blockers.is_empty() {
            return Err(CoreError::Conflict(format!(
                "the database was not compacted: {}",
                blockers
                    .iter()
                    .map(CompactBlocker::describe)
                    .collect::<Vec<_>>()
                    .join(" ")
            )));
        }
        let before = maintenance::db_size(self.db.pool()).await?;
        self.security
            .require_and_record(
                actor,
                Action::SettingsChange,
                &Resource::App,
                json!({
                    "change": "storage.compact",
                    "bytes_before": before.bytes(), "free_bytes": before.free_bytes(),
                }),
            )
            .await?;
        maintenance::vacuum(self.db.pool()).await?;
        let after = maintenance::db_size(self.db.pool()).await?;
        Ok(CompactOutcome {
            bytes_before: before.bytes(),
            bytes_after: after.bytes(),
        })
    }

    /// Asked before anything else is looked at: only a signed-in person who
    /// may change settings. Refusals are on the audit trail.
    async fn require_storage_change(&self, actor: &Actor) -> CoreResult<()> {
        Ok(self
            .security
            .require(actor, Action::SettingsChange, &Resource::App)
            .await?)
    }

    /// Measure in the background now and then, so growth can be shown.
    /// Only for instances with a data folder on disk.
    pub(crate) fn spawn_storage_sampler(&self) {
        if self.measured_data_dir().is_none() {
            return;
        }
        let core = self.clone();
        tokio::spawn(async move {
            tokio::time::sleep(FIRST_SAMPLE_AFTER).await;
            loop {
                if let Err(e) = core.storage_measure().await {
                    tracing::warn!(error = %e, "could not measure the storage use");
                }
                tokio::time::sleep(SAMPLE_EVERY).await;
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn work_started_during_a_compaction_waits_for_it() {
        let core = AppCore::open_in_memory().await.unwrap();
        let compacting = core.work.starts.clone().write_owned().await;
        let start = core.start_task_work(aai_core::id::TaskId::new());
        tokio::pin!(start);
        let early = tokio::time::timeout(std::time::Duration::from_millis(100), &mut start).await;
        assert!(early.is_err(), "the start did not wait: {early:?}");
        drop(compacting);
        // It goes on afterwards (and finds that there is no such task).
        assert!(matches!(start.await, Err(CoreError::NotFound { .. })));
    }

    #[test]
    fn only_the_offered_ages_are_accepted() {
        assert!(RetentionSettings::default().validate().is_ok());
        for d in RETENTION_CHOICES {
            let s = RetentionSettings {
                transcripts_days: Some(d),
                run_logs_days: Some(d),
            };
            assert!(s.validate().is_ok());
        }
        let bad = RetentionSettings {
            transcripts_days: Some(7),
            ..Default::default()
        };
        assert!(bad.validate().is_err());
    }
}
