//! Restoring a backup while the database cannot be opened.
//!
//! The ordinary restore (`AppCore::restore_*`) needs the open application.
//! When the database is what is broken there is none, so the recovery window
//! runs the same three steps of `aai-backup` directly: verify and describe,
//! stage with the one-time token, and let the next start swap it in. The
//! replaced files are moved aside by that swap, never deleted. The audit
//! entry follows at that start ([`crate::AppCore::audit_offline_restore`]).

use super::backup_files;
use crate::AppCore;
use crate::backups::{data_layout, marker};
use aai_backup::{
    AppliedRestore, BackupConfig, BackupEventKind, Control, MarkerKey, Passphrase, RestoreManager,
    RestorePlan, StageOptions, StagedRestore, UndoneSwap, UnexpectedSwap,
};
use aai_core::{CoreError, CoreResult};
use aai_gateway::SecretStore;
use aai_security::{Action, Actor, AuditEntry, AuditOutcome, Resource};
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub struct OfflineRestore {
    data_dir: PathBuf,
    manager: RestoreManager,
    secrets: Arc<dyn SecretStore>,
    key: MarkerKey,
}

impl OfflineRestore {
    /// Fails when the credential store cannot give the key that signs a
    /// staged restore: the next start would refuse it.
    pub fn open(data_dir: &Path, secrets: Arc<dyn SecretStore>) -> CoreResult<Self> {
        let key = marker::marker_key(secrets.as_ref())?;
        let config = BackupConfig::new(data_layout(data_dir), key.clone())?;
        Ok(Self {
            data_dir: data_dir.to_path_buf(),
            manager: RestoreManager::new(config)?,
            secrets,
            key,
        })
    }

    /// A restore that was being swapped in although it is not the one staged
    /// last. It stops every start until it is undone.
    pub fn unfinished_restore(&self) -> CoreResult<Option<UnexpectedSwap>> {
        let expected = marker::expected_restore(self.secrets.as_ref())?;
        Ok(aai_backup::unexpected_swap(
            &data_layout(&self.data_dir).db_path,
            &self.key,
            expected.as_deref(),
        )?)
    }

    /// Put back the data that was there before that restore began, after the
    /// owner confirmed `restore_id`. Nothing is deleted.
    pub fn undo_unfinished_restore(&self, restore_id: &str) -> CoreResult<UndoneSwap> {
        let expected = marker::expected_restore(self.secrets.as_ref())?;
        Ok(aai_backup::undo_unexpected_swap(
            &data_layout(&self.data_dir).db_path,
            &self.key,
            expected.as_deref(),
            restore_id,
        )?)
    }

    /// Step 1: verify one of the listed backups and describe what it replaces.
    pub async fn plan(
        &self,
        archive: &Path,
        passphrase: Option<String>,
    ) -> CoreResult<RestorePlan> {
        if !backup_files(&self.data_dir)?
            .iter()
            .any(|b| b.path == archive)
        {
            return Err(CoreError::not_found("backup", archive.display()));
        }
        let pass = given(passphrase);
        Ok(self
            .manager
            .plan_restore(archive, pass.as_ref(), &Control::new())
            .await?)
    }

    /// Step 2, after the owner confirmed the plan. A safety backup of the
    /// current data is taken first; a damaged database often cannot be
    /// copied, and then the owner may go on without one.
    pub async fn stage(
        &self,
        confirmation_token: &str,
        passphrase: Option<String>,
        allow_without_safety_backup: bool,
    ) -> CoreResult<StagedRestore> {
        let pass = given(passphrase);
        let staged = self
            .manager
            .stage_restore(
                confirmation_token,
                pass.as_ref(),
                None,
                StageOptions {
                    allow_without_safety_backup,
                },
                &Control::new(),
            )
            .await?;
        if let Err(e) = marker::expect_restore(self.secrets.as_ref(), &staged.restore_id) {
            if let Err(undo) = self.manager.cancel_staged_restore() {
                tracing::error!(error = %undo, "the staged restore could not be removed again");
            }
            return Err(e);
        }
        Ok(staged)
    }
}

/// How far back the backup log is searched for an applied restore.
const LOG_SEARCHED: i64 = 200;

impl AppCore {
    /// Write the audit entry of a restore that was prepared in the recovery
    /// window. Returns false, and writes nothing, when the backup log does not
    /// show that restore as applied. Call it after
    /// [`AppCore::verify_audit_trail`]: the first entry written after a
    /// restore changes what that check finds and can explain.
    pub async fn audit_offline_restore(&self, restore_id: &str) -> CoreResult<bool> {
        let Some(applied) = self.applied_in_log(restore_id).await? else {
            return Ok(false);
        };
        let entry = AuditEntry::new(
            &Actor::System,
            Action::BackupRestore,
            &Resource::App,
            AuditOutcome::Allowed,
        )
        .with_reason(
            "A backup was restored from the recovery window. The database could not be opened, so nobody was signed in.",
        )
        .with_details(serde_json::json!({
            "from_recovery_window": true,
            "restore_id": applied.restore_id,
            "applied_at": applied.applied_at,
            "backup_id": applied.backup_id,
            "backup_created_at": applied.backup_created_at,
            "archive_sha256": applied.archive_sha256,
            "replaced": applied.replaced,
            "safety_backup_made": applied.safety_backup.is_some(),
        }));
        self.security.audit().record(entry).await?;
        Ok(true)
    }

    /// Write the audit entry for an unfinished restore that the owner undid
    /// in the recovery window, where the database could not be opened.
    pub async fn audit_offline_undo(&self, restore_id: &str) -> CoreResult<()> {
        let entry = AuditEntry::new(
            &Actor::System,
            Action::BackupRestore,
            &Resource::App,
            AuditOutcome::Allowed,
        )
        .with_reason(
            "An unfinished restore that was not the one staged last was undone from the recovery window: the data that was there before it was put back. Nobody was signed in, because the database could not be opened.",
        )
        .with_details(serde_json::json!({
            "from_recovery_window": true,
            "undone_unexpected_restore": restore_id,
        }));
        self.security.audit().record(entry).await?;
        Ok(())
    }

    async fn applied_in_log(&self, restore_id: &str) -> CoreResult<Option<AppliedRestore>> {
        let log = self.backup_log(LOG_SEARCHED).await?;
        Ok(log
            .into_iter()
            .filter(|e| e.kind == BackupEventKind::RestoreApplied.as_str())
            .filter_map(|e| serde_json::from_value::<AppliedRestore>(e.payload).ok())
            .find(|a| a.restore_id == restore_id))
    }
}

fn given(passphrase: Option<String>) -> Option<Passphrase> {
    passphrase.filter(|p| !p.is_empty()).map(Passphrase::new)
}
