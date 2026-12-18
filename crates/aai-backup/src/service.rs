//! [`BackupService`]: the entry point the application uses while its
//! database is open.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::sync::broadcast;

use aai_storage::Db;

use crate::apply::{AppliedRestore, PendingRestore, clear_restore_result, read_restore_result};
use crate::backup::{
    BackupOptions, BackupReport, CreateContext, create_backup, remove_stale_partials,
};
use crate::catalog::{
    CatalogEntry, descriptor_path, mark_verified, read_descriptor, scan_destination,
};
use crate::control::{Clock, Control, SystemClock};
use crate::crypto::Passphrase;
use crate::error::{BackupError, BackupResult};
use crate::export::{
    CompanyExportReport, EventExportFilter, ImportOptions, ImportReport, TabularExportReport,
    TabularFormat, export_company, export_events, export_tasks, import_company,
};
use crate::fsutil::remove_file_if_exists;
use crate::history::{BackupEventKind, BackupLogEntry, BackupRecord, BackupStatus, HistoryRepo};
use crate::manifest::BackupKind;
use crate::planner::{BackupConfig, RestoreManager, RestorePlan, StageOptions};
use crate::restore::StagedRestore;
use crate::schedule::{
    KeptBackup, PruneCandidate, RetentionPolicy, SCHEDULE_SETTINGS_KEY, ScheduleSettings, due_now,
    next_due, plan_prune,
};
use crate::verify::{VerifyReport, verify_archive};

/// Something the backup subsystem did. Broadcast to subscribers and stored in
/// the `backup_log` table.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BackupEvent {
    pub id: String,
    pub kind: BackupEventKind,
    pub at: DateTime<Utc>,
    /// Human-readable one-liner for activity feeds.
    pub summary: String,
    /// Structured details. Never contains a passphrase or a secret value.
    pub payload: serde_json::Value,
}

/// Result of a retention run over one destination folder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PruneReport {
    pub destination: PathBuf,
    /// Archive files that were deleted (each together with its descriptor).
    pub deleted: Vec<PathBuf>,
    pub kept: Vec<KeptBackup>,
    pub freed_bytes: u64,
    /// `.partial` leftovers of interrupted backups that were removed.
    pub stale_partials_removed: Vec<PathBuf>,
}

#[derive(Clone)]
pub struct BackupService {
    db: Db,
    restore: RestoreManager,
    repo: HistoryRepo,
    clock: Arc<dyn Clock>,
    events: broadcast::Sender<BackupEvent>,
}

impl BackupService {
    /// `db` must be the open database stored at `config.layout.db_path`.
    pub fn new(db: Db, config: BackupConfig) -> BackupResult<Self> {
        let repo = HistoryRepo::new(db.pool().clone());
        let (events, _) = broadcast::channel(256);
        Ok(Self {
            db,
            restore: RestoreManager::new(config)?,
            repo,
            clock: Arc::new(SystemClock),
            events,
        })
    }

    /// Replace the clock (tests, simulations).
    pub fn with_clock(mut self, clock: Arc<dyn Clock>) -> Self {
        self.restore = self.restore.with_clock(clock.clone());
        self.clock = clock;
        self
    }

    pub fn config(&self) -> &BackupConfig {
        self.restore.config()
    }

    /// The restore planner, which also works without an open database.
    pub fn restore_manager(&self) -> &RestoreManager {
        &self.restore
    }

    /// Live feed of backup events. Lagging subscribers miss events rather than slow the service.
    pub fn subscribe(&self) -> broadcast::Receiver<BackupEvent> {
        self.events.subscribe()
    }

    async fn emit(&self, kind: BackupEventKind, summary: String, payload: serde_json::Value) {
        let event = BackupEvent {
            id: uuid::Uuid::now_v7().to_string(),
            kind,
            at: self.clock.now(),
            summary,
            payload,
        };
        tracing::info!(kind = kind.as_str(), summary = %event.summary, "backup event");
        let entry = BackupLogEntry {
            id: event.id.clone(),
            at: event.at,
            kind: kind.as_str().to_string(),
            summary: event.summary.clone(),
            payload: event.payload.clone(),
        };
        // The operation the event describes has already happened; failing to
        // record it must not turn it into a failure, but it must be visible.
        if let Err(e) = self.repo.log(&entry).await {
            tracing::error!(error = %e, kind = kind.as_str(), "could not write the backup log");
        }
        // No subscribers is normal.
        let _ = self.events.send(event);
    }

    // ---- Backups ----

    /// Create a backup of the live database and the layout's data roots.
    ///
    /// The database copy is taken by SQLite while the application keeps
    /// running. The archive appears under its final name only when it is
    /// complete, fsynced and (with `verify_after`) verified; a failed or
    /// cancelled run leaves no archive behind.
    pub async fn create_backup(
        &self,
        options: BackupOptions,
        control: &Control,
    ) -> BackupResult<BackupReport> {
        let started_at = self.clock.now();
        self.emit(
            BackupEventKind::BackupStarted,
            format!("{} backup started", options.kind.as_str()),
            serde_json::json!({ "kind": options.kind, "destination": options.destination_dir, "encrypted": options.passphrase.is_some() }),
        )
        .await;
        let config = self.config();
        let ctx = CreateContext {
            pool: self.db.pool(),
            roots: &config.layout.roots,
            work_dir: &config.work_dir,
            now: started_at,
        };
        let result = create_backup(ctx, &options, control).await;
        let finished_at = self.clock.now();
        match &result {
            Ok(report) => {
                let record = BackupRecord {
                    id: report.backup_id.clone(),
                    kind: report.kind,
                    status: BackupStatus::Completed,
                    path: Some(report.path.clone()),
                    size_bytes: Some(report.size_bytes),
                    archive_sha256: Some(report.archive_sha256.clone()),
                    encrypted: report.encrypted,
                    verified_at: report.verified.then_some(finished_at),
                    started_at,
                    finished_at,
                    error: None,
                    summary: serde_json::json!({
                        "file_count": report.file_count,
                        "content_bytes": report.content_bytes,
                        "schema_version": report.schema_version,
                        "warnings": report.warnings,
                    }),
                    pruned_at: None,
                };
                if let Err(e) = self.repo.insert(&record).await {
                    tracing::error!(error = %e, backup_id = %report.backup_id, "could not record the backup in the history");
                }
                self.emit(
                    BackupEventKind::BackupCompleted,
                    format!(
                        "{} backup completed ({} bytes)",
                        report.kind.as_str(),
                        report.size_bytes
                    ),
                    serde_json::json!({
                        "backup_id": report.backup_id,
                        "kind": report.kind,
                        "path": report.path,
                        "size_bytes": report.size_bytes,
                        "encrypted": report.encrypted,
                        "verified": report.verified,
                        "warnings": report.warnings,
                    }),
                )
                .await;
            }
            Err(e) => {
                let cancelled = matches!(e, BackupError::Cancelled);
                let record = BackupRecord {
                    id: uuid::Uuid::now_v7().to_string(),
                    kind: options.kind,
                    status: if cancelled {
                        BackupStatus::Cancelled
                    } else {
                        BackupStatus::Failed
                    },
                    path: None,
                    size_bytes: None,
                    archive_sha256: None,
                    encrypted: options.passphrase.is_some(),
                    verified_at: None,
                    started_at,
                    finished_at,
                    error: Some(e.to_string()),
                    summary: serde_json::json!({ "code": e.code() }),
                    pruned_at: None,
                };
                if let Err(log_error) = self.repo.insert(&record).await {
                    tracing::error!(error = %log_error, "could not record the failed backup in the history");
                }
                self.emit(
                    if cancelled { BackupEventKind::BackupCancelled } else { BackupEventKind::BackupFailed },
                    format!("{} backup {}: {e}", options.kind.as_str(), if cancelled { "cancelled" } else { "failed" }),
                    serde_json::json!({ "kind": options.kind, "code": e.code(), "error": e.to_string() }),
                )
                .await;
            }
        }
        result
    }

    /// Fully verify an archive (see [`verify_archive`]) and record the result
    /// in its descriptor and in the history.
    pub async fn verify(
        &self,
        archive: &Path,
        passphrase: Option<&Passphrase>,
        control: &Control,
    ) -> BackupResult<VerifyReport> {
        let config = self.config();
        let report = verify_archive(
            archive,
            passphrase,
            &config.work_dir,
            &config.limits,
            control,
        )
        .await?;
        let now = self.clock.now();
        mark_verified(archive, now)?;
        self.repo
            .mark_verified(&report.manifest.backup_id, now)
            .await?;
        self.emit(
            BackupEventKind::BackupVerified,
            format!("backup {} verified", report.manifest.backup_id),
            serde_json::json!({ "backup_id": report.manifest.backup_id, "path": archive, "compatibility": report.compatibility }),
        )
        .await;
        Ok(report)
    }

    /// Archives in `dir` that this crate created (identified by descriptor), newest first.
    pub fn list_backups(&self, dir: &Path) -> BackupResult<Vec<CatalogEntry>> {
        scan_destination(dir)
    }

    /// Finished backup attempts, most recent first.
    pub async fn history(&self, limit: i64) -> BackupResult<Vec<BackupRecord>> {
        self.repo.list(limit).await
    }

    /// The backup activity log, most recent first.
    pub async fn log(&self, limit: i64) -> BackupResult<Vec<BackupLogEntry>> {
        self.repo.recent_log(limit).await
    }

    // ---- Schedule and retention ----

    pub async fn schedule(&self) -> BackupResult<ScheduleSettings> {
        Ok(self
            .db
            .settings()
            .get::<ScheduleSettings>(SCHEDULE_SETTINGS_KEY)
            .await?
            .unwrap_or_default())
    }

    pub async fn set_schedule(&self, settings: &ScheduleSettings) -> BackupResult<()> {
        settings.validate()?;
        if let Some(names) = &settings.include_roots {
            for name in names {
                if self.config().layout.root(name).is_none() {
                    return Err(BackupError::Invalid(format!("unknown data root {name:?}")));
                }
            }
        }
        self.db
            .settings()
            .set(SCHEDULE_SETTINGS_KEY, settings)
            .await?;
        self.emit(
            BackupEventKind::ScheduleChanged,
            if settings.enabled {
                format!("scheduled backups every {} h", settings.interval_hours)
            } else {
                "scheduled backups disabled".into()
            },
            serde_json::to_value(settings)?,
        )
        .await;
        Ok(())
    }

    /// Whether a scheduled backup is due at the service clock's "now".
    pub async fn scheduled_backup_due(&self) -> BackupResult<bool> {
        let settings = self.schedule().await?;
        let last = self.repo.last_success(BackupKind::Scheduled).await?;
        Ok(due_now(&settings, last, self.clock.now()))
    }

    /// When the next scheduled backup becomes due (`None`: scheduling inactive).
    pub async fn next_scheduled_backup(&self) -> BackupResult<Option<DateTime<Utc>>> {
        let settings = self.schedule().await?;
        let last = self.repo.last_success(BackupKind::Scheduled).await?;
        Ok(next_due(&settings, last, self.clock.now()))
    }

    /// What the application's scheduler calls on its tick: if a scheduled
    /// backup is due, create it and then apply retention to the destination.
    /// Returns `None` when nothing was due.
    ///
    /// No passphrase is ever stored by this crate; to encrypt scheduled
    /// backups the application supplies it on every call (for example from
    /// the OS credential store).
    pub async fn run_scheduled_if_due(
        &self,
        passphrase: Option<Passphrase>,
        control: &Control,
    ) -> BackupResult<Option<(BackupReport, PruneReport)>> {
        let settings = self.schedule().await?;
        let last = self.repo.last_success(BackupKind::Scheduled).await?;
        if !due_now(&settings, last, self.clock.now()) {
            return Ok(None);
        }
        let Some(destination) = settings.destination_dir.clone() else {
            return Ok(None);
        };
        let mut options = BackupOptions::new(BackupKind::Scheduled, &destination);
        options.passphrase = passphrase;
        options.include_roots = settings.include_roots.clone();
        let report = self.create_backup(options, control).await?;
        let pruned = self.prune(&destination, &settings.retention).await?;
        Ok(Some((report, pruned)))
    }

    /// Apply `policy` to the archives in `destination`.
    ///
    /// Only files identified by a matching descriptor are ever considered;
    /// everything else in the folder is ignored. See [`plan_prune`] for what
    /// is never deleted.
    pub async fn prune(
        &self,
        destination: &Path,
        policy: &RetentionPolicy,
    ) -> BackupResult<PruneReport> {
        let now = self.clock.now();
        let stale_partials_removed = remove_stale_partials(destination)?;
        let entries = scan_destination(destination)?;
        let candidates: Vec<PruneCandidate> = entries
            .iter()
            .map(|e| PruneCandidate {
                id: e.descriptor.backup_id.clone(),
                kind: e.descriptor.kind,
                created_at: e.descriptor.created_at,
                size_bytes: e.descriptor.size_bytes,
                verified: e.is_verified(),
            })
            .collect();
        let plan = plan_prune(&candidates, policy, now);

        let mut deleted = Vec::new();
        let mut freed_bytes = 0u64;
        for id in &plan.delete {
            let Some(entry) = entries.iter().find(|e| &e.descriptor.backup_id == id) else {
                continue;
            };
            // Re-check ownership immediately before deleting: the file must
            // still be the one its descriptor describes.
            match read_descriptor(&entry.path)? {
                Some(current) if current.backup_id == *id => {}
                _ => {
                    tracing::warn!(path = %entry.path.display(), "archive changed since it was listed; not deleting it");
                    continue;
                }
            }
            remove_file_if_exists(&entry.path)
                .map_err(|e| BackupError::io_at("delete", &entry.path, e))?;
            let descriptor = descriptor_path(&entry.path);
            remove_file_if_exists(&descriptor)
                .map_err(|e| BackupError::io_at("delete", &descriptor, e))?;
            self.repo.mark_pruned(id, now).await?;
            freed_bytes += entry.descriptor.size_bytes;
            deleted.push(entry.path.clone());
        }
        let report = PruneReport {
            destination: destination.to_path_buf(),
            deleted,
            kept: plan.keep,
            freed_bytes,
            stale_partials_removed,
        };
        if !report.deleted.is_empty() || !report.stale_partials_removed.is_empty() {
            self.emit(
                BackupEventKind::PruneCompleted,
                format!("retention deleted {} backup(s), freeing {} bytes", report.deleted.len(), report.freed_bytes),
                serde_json::json!({ "destination": destination, "deleted": report.deleted, "kept": report.kept.len(), "freed_bytes": report.freed_bytes }),
            )
            .await;
        }
        Ok(report)
    }

    // ---- Restore ----

    /// Step 1 of a restore. See [`RestoreManager::plan_restore`].
    pub async fn plan_restore(
        &self,
        archive: &Path,
        passphrase: Option<&Passphrase>,
        control: &Control,
    ) -> BackupResult<RestorePlan> {
        let plan = self
            .restore
            .plan_restore(archive, passphrase, control)
            .await?;
        self.emit(
            BackupEventKind::RestorePlanned,
            format!("restore of backup {} planned", plan.description.backup_id),
            serde_json::json!({ "backup_id": plan.description.backup_id, "archive": archive, "expires_at": plan.expires_at }),
        )
        .await;
        Ok(plan)
    }

    /// Step 2 of a restore. See [`RestoreManager::stage_restore`]. The live
    /// database stays open and usable; anything written to it after this
    /// call is replaced when the restore is applied at the next start.
    pub async fn stage_restore(
        &self,
        confirmation_token: &str,
        passphrase: Option<&Passphrase>,
        options: StageOptions,
        control: &Control,
    ) -> BackupResult<StagedRestore> {
        let result = self
            .restore
            .stage_restore(
                confirmation_token,
                passphrase,
                Some(self.db.pool()),
                options,
                control,
            )
            .await;
        match &result {
            Ok(staged) => {
                self.emit(
                    BackupEventKind::RestoreStaged,
                    format!(
                        "restore staged; it will replace {} on the next start",
                        staged.will_replace.join(", ")
                    ),
                    serde_json::json!({
                        "restore_id": staged.restore_id,
                        "will_replace": staged.will_replace,
                        "safety_backup": staged.safety_backup,
                        "migrated": staged.migrated,
                        "warnings": staged.warnings,
                    }),
                )
                .await;
            }
            Err(e) => {
                self.emit(
                    BackupEventKind::RestoreStagingFailed,
                    format!("staging the restore failed: {e}"),
                    serde_json::json!({ "code": e.code(), "error": e.to_string() }),
                )
                .await;
            }
        }
        result
    }

    pub fn pending_restore(&self) -> BackupResult<Option<PendingRestore>> {
        self.restore.pending_restore()
    }

    pub async fn cancel_staged_restore(&self) -> BackupResult<()> {
        self.restore.cancel_staged_restore()?;
        self.emit(
            BackupEventKind::RestoreCancelled,
            "staged restore cancelled".into(),
            serde_json::Value::Null,
        )
        .await;
        Ok(())
    }

    /// Call once after startup, when the database is open: if
    /// `apply_staged_at_startup` applied a restore that has not been
    /// acknowledged yet, log it and return it (so the UI can report it and
    /// ask for the credentials in `secret_refs`). Returns `None` otherwise.
    pub async fn acknowledge_restore_result(&self) -> BackupResult<Option<AppliedRestore>> {
        let db_path = &self.config().layout.db_path;
        let Some(applied) = read_restore_result(db_path)? else {
            return Ok(None);
        };
        let entry = BackupLogEntry {
            id: uuid::Uuid::now_v7().to_string(),
            at: applied.applied_at,
            kind: BackupEventKind::RestoreApplied.as_str().to_string(),
            summary: format!(
                "backup {} restored ({})",
                applied.backup_id,
                applied.replaced.join(", ")
            ),
            payload: serde_json::to_value(&applied)?,
        };
        // The log entry must exist before the result file is removed.
        self.repo.log(&entry).await?;
        clear_restore_result(db_path)?;
        let event = BackupEvent {
            id: entry.id,
            kind: BackupEventKind::RestoreApplied,
            at: entry.at,
            summary: entry.summary,
            payload: entry.payload,
        };
        tracing::info!(restore_id = %applied.restore_id, "restore acknowledged");
        // No subscribers is normal.
        let _ = self.events.send(event);
        Ok(Some(applied))
    }

    // ---- Export / import ----

    pub async fn export_company(
        &self,
        company_id: &str,
        dest: &Path,
        control: &Control,
    ) -> BackupResult<CompanyExportReport> {
        let report = export_company(self.db.pool(), company_id, dest, control).await?;
        self.emit(
            BackupEventKind::ExportCompleted,
            format!("company {:?} exported", report.company_name),
            serde_json::json!({ "what": "company", "company_id": company_id, "path": dest, "rows": report.rows }),
        )
        .await;
        Ok(report)
    }

    pub async fn import_company(
        &self,
        bundle: &Path,
        options: &ImportOptions,
        control: &Control,
    ) -> BackupResult<ImportReport> {
        match import_company(self.db.pool(), bundle, options, control).await {
            Ok(report) => {
                self.emit(
                    BackupEventKind::ImportCompleted,
                    format!("company {:?} imported", report.company_name),
                    serde_json::json!({ "company_id": report.company_id, "source_company_id": report.source_company_id, "rows": report.rows }),
                )
                .await;
                Ok(report)
            }
            Err(e) => {
                self.emit(
                    BackupEventKind::ImportFailed,
                    format!("company import failed: {e}"),
                    serde_json::json!({ "bundle": bundle, "code": e.code() }),
                )
                .await;
                Err(e)
            }
        }
    }

    pub async fn export_tasks(
        &self,
        company_id: Option<&str>,
        format: TabularFormat,
        dest: &Path,
        control: &Control,
    ) -> BackupResult<TabularExportReport> {
        let report = export_tasks(self.db.pool(), company_id, format, dest, control).await?;
        self.emit(
            BackupEventKind::ExportCompleted,
            format!("{} task(s) exported", report.rows),
            serde_json::json!({ "what": "tasks", "company_id": company_id, "path": dest, "rows": report.rows }),
        )
        .await;
        Ok(report)
    }

    pub async fn export_events(
        &self,
        filter: &EventExportFilter,
        format: TabularFormat,
        dest: &Path,
        control: &Control,
    ) -> BackupResult<TabularExportReport> {
        let report = export_events(self.db.pool(), filter, format, dest, control).await?;
        self.emit(
            BackupEventKind::ExportCompleted,
            format!("{} event(s) exported", report.rows),
            serde_json::json!({ "what": "events", "path": dest, "rows": report.rows }),
        )
        .await;
        Ok(report)
    }
}
