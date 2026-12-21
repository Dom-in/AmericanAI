//! Backups of the data folder, as the owner uses them: create one now, list
//! them, copy one elsewhere, and restore in the three steps `aai-backup`
//! requires (plan, confirm with the plan's token, stage; the staged data is
//! swapped in when the app next starts, see [`startup`]).
//!
//! Creating and restoring are human actions: each is authorised by the
//! security service for the signed-in person and put on the audit trail
//! before it is carried out.

mod export;
pub mod marker;
pub mod startup;

pub use export::{ExportedBackup, destination_problem};
pub use startup::StartupReport;

use crate::AppCore;
use crate::attachments::ATTACHMENTS_DIR_NAME;
use aai_backup::{
    AppliedRestore, BackupConfig, BackupKind, BackupOptions, BackupRecord, BackupReport,
    BackupService, CancelFlag, CatalogEntry, Control, DataLayout, DataRoot, MIN_PASSPHRASE_CHARS,
    Passphrase, PendingRestore, RestorePlan, StageOptions, StagedRestore,
};
use aai_core::{CoreError, CoreResult};
use aai_security::{Action, Actor, Resource};
use aai_storage::Db;
use chrono::{DateTime, Utc};
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// The database file inside the data folder.
pub const DB_FILE_NAME: &str = "americanai.db";
/// Backups the owner makes, and the copies kept before migrations.
pub const BACKUPS_DIR_NAME: &str = "backups";
/// Company workspaces: the files employees read and write.
pub const WORKSPACES_DIR_NAME: &str = "workspaces";
/// Folders of further agent-app accounts (`ext_agents`). The vendor's app
/// keeps its login there: never part of a backup.
pub const AGENT_ACCOUNTS_DIR_NAME: &str = "agent-accounts";

/// What a backup of this installation contains: the database, the company
/// workspaces and the files attached to messages. Build output and dependency folders inside workspaces are left
/// out (they can be rebuilt and are often large). Logs and the sign-ins of agent apps
/// ([`AGENT_ACCOUNTS_DIR_NAME`]) are not backed up.
pub fn data_layout(data_dir: &Path) -> DataLayout {
    DataLayout::new(data_dir.join(DB_FILE_NAME))
        .with_root(
            DataRoot::new(WORKSPACES_DIR_NAME, data_dir.join(WORKSPACES_DIR_NAME))
                .exclude(["target", "node_modules"]),
        )
        .with_root(DataRoot::new(
            ATTACHMENTS_DIR_NAME,
            data_dir.join(ATTACHMENTS_DIR_NAME),
        ))
}

/// Which folder of the data folder a backup is in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum BackupFolder {
    /// `backups`: made by the owner, or kept before a migration.
    Backups,
    /// `safety-backups`: taken automatically before a restore replaced data.
    Safety,
}

/// One backup archive on disk.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BackupEntry {
    pub path: PathBuf,
    pub file_name: String,
    pub folder: BackupFolder,
    pub backup_id: String,
    pub kind: BackupKind,
    pub size_bytes: u64,
    /// Uncompressed size of what was backed up.
    pub content_bytes: u64,
    pub encrypted: bool,
    pub created_at: DateTime<Utc>,
    /// When the archive last passed a full verification (`None`: never).
    pub verified_at: Option<DateTime<Utc>>,
    pub app_version: String,
    pub schema_version: Option<i64>,
}

impl BackupEntry {
    fn new(entry: CatalogEntry, folder: BackupFolder) -> Self {
        let d = entry.descriptor;
        Self {
            file_name: d.file_name,
            path: entry.path,
            folder,
            backup_id: d.backup_id,
            kind: d.kind,
            size_bytes: d.size_bytes,
            content_bytes: d.content_bytes,
            encrypted: d.encrypted,
            created_at: d.created_at,
            verified_at: d.verified_at,
            app_version: d.app_version,
            schema_version: d.schema_version,
        }
    }
}

/// Where backups go and what is in progress or pending.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct BackupStatus {
    pub data_dir: PathBuf,
    pub backups_dir: PathBuf,
    pub safety_dir: PathBuf,
    /// The operation running now (`create`, `plan_restore`, `stage_restore`), if any.
    pub running: Option<String>,
    /// A restore staged and waiting for the next start.
    pub pending_restore: Option<PendingRestore>,
    /// The restore applied at this start, until the app closes.
    pub applied_restore: Option<AppliedRestore>,
    pub startup: StartupReport,
    pub min_passphrase_chars: usize,
}

/// Backups of one data folder, held by [`AppCore`] when it was opened from one.
pub(crate) struct Backups {
    data_dir: PathBuf,
    service: BackupService,
    startup: StartupReport,
    applied: Mutex<Option<AppliedRestore>>,
    /// One long operation at a time, with the flag that cancels it.
    running: Mutex<Option<(&'static str, CancelFlag)>>,
}

impl Backups {
    /// Build the service over the open database and record the restore that
    /// startup applied, if any. Problems that do not stop the app become notices.
    pub(crate) async fn open(
        db: Db,
        data_dir: &Path,
        startup: StartupReport,
        marker_key: aai_backup::MarkerKey,
    ) -> CoreResult<Self> {
        let service =
            BackupService::new(db, BackupConfig::new(data_layout(data_dir), marker_key)?)?;
        let mut startup = startup;
        if let Err(e) = aai_backup::remove_stale_partials(&data_dir.join(BACKUPS_DIR_NAME)) {
            tracing::error!(error = %e, "could not remove unfinished backup files");
            startup.notices.push(format!(
                "Unfinished files of an interrupted backup could not be removed: {e}"
            ));
        }
        let applied = match service.acknowledge_restore_result().await {
            Ok(applied) => applied,
            Err(e) => {
                tracing::error!(error = %e, "the applied restore could not be recorded");
                startup.notices.push(format!(
                    "A restore was applied, but it could not be recorded in the backup log: {e}"
                ));
                None
            }
        };
        Ok(Self {
            data_dir: data_dir.to_path_buf(),
            service,
            startup,
            applied: Mutex::new(applied),
            running: Mutex::new(None),
        })
    }

    fn backups_dir(&self) -> PathBuf {
        self.data_dir.join(BACKUPS_DIR_NAME)
    }

    fn begin(&self, what: &'static str) -> CoreResult<Running<'_>> {
        let mut running = self.running.lock().unwrap_or_else(|p| p.into_inner());
        if let Some((other, _)) = running.as_ref() {
            return Err(CoreError::Conflict(format!(
                "another backup operation ({other}) is running; wait for it or cancel it"
            )));
        }
        let flag = CancelFlag::new();
        *running = Some((what, flag.clone()));
        Ok(Running {
            owner: self,
            control: Control::new().with_cancel(flag),
        })
    }
}

/// Marks an operation as running until dropped.
struct Running<'a> {
    owner: &'a Backups,
    control: Control,
}

impl Drop for Running<'_> {
    fn drop(&mut self) {
        *self.owner.running.lock().unwrap_or_else(|p| p.into_inner()) = None;
    }
}

/// Every backup in the two folders, newest first. Reads the folders only.
pub(crate) fn list_folders(backups_dir: &Path, safety_dir: &Path) -> CoreResult<Vec<BackupEntry>> {
    let mut all = Vec::new();
    for (dir, folder) in [
        (backups_dir, BackupFolder::Backups),
        (safety_dir, BackupFolder::Safety),
    ] {
        let found = aai_backup::catalog::scan_destination(dir)?;
        all.extend(found.into_iter().map(|e| BackupEntry::new(e, folder)));
    }
    all.sort_by_key(|b| std::cmp::Reverse(b.created_at));
    Ok(all)
}

fn passphrase(value: Option<String>) -> Option<Passphrase> {
    value.filter(|p| !p.is_empty()).map(Passphrase::new)
}

impl AppCore {
    fn backup_state(&self) -> CoreResult<&Backups> {
        self.backups.as_deref().ok_or_else(|| {
            CoreError::Invalid(
                "backups are only available when the app runs from a data folder".into(),
            )
        })
    }

    /// Whether an undo of `restore_id` from the recovery window finished.
    pub(crate) fn undone_swap_recorded(&self, restore_id: &str) -> CoreResult<bool> {
        let config = self.backup_state()?.service.config();
        Ok(aai_backup::undone_swap_recorded(
            &config.layout.db_path,
            &config.marker_key,
            restore_id,
        ))
    }

    /// The newest lines of the backup activity log.
    pub(crate) async fn backup_log(
        &self,
        limit: i64,
    ) -> CoreResult<Vec<aai_backup::BackupLogEntry>> {
        Ok(self.backup_state()?.service.log(limit).await?)
    }

    /// The restore applied at this start, if any.
    pub fn applied_restore(&self) -> Option<AppliedRestore> {
        self.backups
            .as_deref()
            .and_then(|b| b.applied.lock().unwrap_or_else(|p| p.into_inner()).clone())
    }

    pub fn backup_status(&self) -> CoreResult<BackupStatus> {
        let b = self.backup_state()?;
        Ok(BackupStatus {
            data_dir: b.data_dir.clone(),
            backups_dir: b.backups_dir(),
            safety_dir: b.service.config().safety_dir.clone(),
            running: b
                .running
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .as_ref()
                .map(|(what, _)| (*what).to_string()),
            pending_restore: b.service.pending_restore()?,
            applied_restore: b.applied.lock().unwrap_or_else(|p| p.into_inner()).clone(),
            startup: b.startup.clone(),
            min_passphrase_chars: MIN_PASSPHRASE_CHARS,
        })
    }

    /// Every backup in the backups and safety-backups folders, newest first.
    pub fn backups_list(&self) -> CoreResult<Vec<BackupEntry>> {
        let b = self.backup_state()?;
        list_folders(&b.backups_dir(), &b.service.config().safety_dir)
    }

    /// Recent backup attempts, including failed and cancelled ones.
    pub async fn backup_history(&self, limit: i64) -> CoreResult<Vec<BackupRecord>> {
        Ok(self
            .backup_state()?
            .service
            .history(limit.clamp(1, 200))
            .await?)
    }

    /// Back up the database and the company workspaces now, into the backups
    /// folder. With a passphrase the archive is encrypted; the passphrase is
    /// not stored anywhere and is needed to restore.
    pub async fn backup_create(
        &self,
        actor: &Actor,
        passphrase_text: Option<String>,
    ) -> CoreResult<BackupReport> {
        let b = self.backup_state()?;
        let pass = passphrase(passphrase_text);
        self.security
            .require_and_record(
                actor,
                Action::BackupCreate,
                &Resource::App,
                serde_json::json!({ "kind": "manual", "encrypted": pass.is_some() }),
            )
            .await?;
        let running = b.begin("create")?;
        let mut options = BackupOptions::new(BackupKind::Manual, b.backups_dir());
        options.passphrase = pass;
        Ok(b.service.create_backup(options, &running.control).await?)
    }

    /// Cancel the backup operation that is running, if any. Returns whether
    /// one was. Authorised and recorded like starting one.
    pub async fn backup_cancel(&self, actor: &Actor) -> CoreResult<bool> {
        let b = self.backup_state()?;
        let what = b
            .running
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .as_ref()
            .map(|(what, _)| *what);
        self.security
            .require_and_record(
                actor,
                Action::BackupCreate,
                &Resource::App,
                serde_json::json!({ "cancel": what }),
            )
            .await?;
        let running = b.running.lock().unwrap_or_else(|p| p.into_inner());
        Ok(match running.as_ref() {
            Some((_, flag)) => {
                flag.cancel();
                true
            }
            None => false,
        })
    }

    /// Copy one of the listed backups to `destination` (an existing folder
    /// outside the data folder). The archive holds all the data, so only a
    /// signed-in person may export it, and the export is recorded.
    pub async fn backup_export(
        &self,
        actor: &Actor,
        archive: &Path,
        destination: &Path,
    ) -> CoreResult<ExportedBackup> {
        let b = self.backup_state()?;
        if actor.human().is_none() {
            return Err(CoreError::PermissionDenied(
                "only a signed-in person can export a backup".into(),
            ));
        }
        let known = self.backups_list()?.into_iter().any(|e| e.path == archive);
        if !known {
            return Err(CoreError::not_found("backup", archive.display()));
        }
        self.security
            .require_and_record(
                actor,
                Action::BackupCreate,
                &Resource::App,
                serde_json::json!({ "export": archive, "destination": destination }),
            )
            .await?;
        export::export_archive(archive, destination, &b.data_dir)
    }

    /// Restore step 1: verify `archive` completely and describe exactly what
    /// restoring it would replace. Nothing changes. The plan carries a
    /// one-time token, valid for a few minutes, that step 2 needs.
    pub async fn restore_plan(
        &self,
        archive: &Path,
        passphrase_text: Option<String>,
    ) -> CoreResult<RestorePlan> {
        let b = self.backup_state()?;
        if !archive.is_absolute() || !archive.is_file() {
            return Err(CoreError::Invalid(format!(
                "{} is not a backup file",
                archive.display()
            )));
        }
        let pass = passphrase(passphrase_text);
        let running = b.begin("plan_restore")?;
        Ok(b.service
            .plan_restore(archive, pass.as_ref(), &running.control)
            .await?)
    }

    /// Restore step 2, after the owner confirmed the plan: take a safety
    /// backup of the current data and stage the replacement. The live data is
    /// not touched; the restore is applied when the app next starts, and
    /// anything changed until then is replaced too.
    pub async fn restore_stage(
        &self,
        actor: &Actor,
        confirmation_token: &str,
        passphrase_text: Option<String>,
        allow_without_safety_backup: bool,
    ) -> CoreResult<StagedRestore> {
        let b = self.backup_state()?;
        self.security
            .require_and_record(
                actor,
                Action::BackupRestore,
                &Resource::App,
                serde_json::json!({ "allow_without_safety_backup": allow_without_safety_backup }),
            )
            .await?;
        let pass = passphrase(passphrase_text);
        let running = b.begin("stage_restore")?;
        let staged = b
            .service
            .stage_restore(
                confirmation_token,
                pass.as_ref(),
                StageOptions {
                    allow_without_safety_backup,
                },
                &running.control,
            )
            .await?;
        if let Err(e) = marker::expect_restore(self.secrets.as_ref(), &staged.restore_id) {
            if let Err(undo) = b.service.cancel_staged_restore().await {
                tracing::error!(error = %undo, "the staged restore could not be removed again");
            }
            return Err(e);
        }
        Ok(staged)
    }

    /// The restore applied by this process at this start, if any. A result
    /// file in the data folder without that apply is not trusted for this.
    pub fn restore_applied_at_this_start(&self) -> Option<AppliedRestore> {
        let b = self.backups.as_deref()?;
        b.startup.restore_applied.then(|| self.applied_restore())?
    }

    /// Drop a staged restore before it is applied. The live data was never
    /// touched. Needs the same authority as staging it, and is recorded.
    pub async fn restore_cancel_staged(&self, actor: &Actor) -> CoreResult<()> {
        let b = self.backup_state()?;
        self.security
            .require_and_record(
                actor,
                Action::BackupRestore,
                &Resource::App,
                serde_json::json!({ "cancel_staged": true }),
            )
            .await?;
        b.service.cancel_staged_restore().await?;
        marker::clear_expected_restore(self.secrets.as_ref())?;
        Ok(())
    }

    /// Whether a restore is staged and waiting for the next start.
    pub fn restore_pending(&self) -> CoreResult<bool> {
        Ok(self.backup_state()?.service.pending_restore()?.is_some())
    }

    /// Delete the data the restore applied at this start replaced (kept on
    /// disk until now). Needs the same authority as restoring.
    pub async fn restore_discard_previous(&self, actor: &Actor) -> CoreResult<()> {
        let b = self.backup_state()?;
        let applied = b
            .applied
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
            .ok_or_else(|| CoreError::Invalid("no restore was applied at this start".into()))?;
        self.security
            .require_and_record(
                actor,
                Action::BackupRestore,
                &Resource::App,
                serde_json::json!({ "discard_previous_state": applied.previous_state_dirs }),
            )
            .await?;
        aai_backup::remove_previous_state(&applied)?;
        let mut kept = b.applied.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(a) = kept.as_mut() {
            a.previous_state_dirs.clear();
        }
        Ok(())
    }
}

/// Shared ownership for [`AppCore`], which is `Clone`.
pub(crate) type SharedBackups = Option<Arc<Backups>>;
