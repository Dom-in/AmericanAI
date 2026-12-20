//! Restoring a backup while the database cannot be opened.
//!
//! The ordinary restore (`AppCore::restore_*`) needs the open application.
//! When the database is what is broken there is none, so the recovery window
//! runs the same three steps of `aai-backup` directly: verify and describe,
//! stage with the one-time token, and let the next start swap it in. The
//! replaced files are moved aside by that swap, never deleted.

use super::backup_files;
use crate::backups::{data_layout, marker};
use aai_backup::{
    BackupConfig, Control, Passphrase, RestoreManager, RestorePlan, StageOptions, StagedRestore,
};
use aai_core::{CoreError, CoreResult};
use aai_gateway::SecretStore;
use std::path::{Path, PathBuf};

pub struct OfflineRestore {
    data_dir: PathBuf,
    manager: RestoreManager,
}

impl OfflineRestore {
    /// Fails when the credential store cannot give the key that signs a
    /// staged restore: the next start would refuse it.
    pub fn open(data_dir: &Path, secrets: &dyn SecretStore) -> CoreResult<Self> {
        let key = marker::marker_key(secrets)?;
        let config = BackupConfig::new(data_layout(data_dir), key)?;
        Ok(Self {
            data_dir: data_dir.to_path_buf(),
            manager: RestoreManager::new(config)?,
        })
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
        Ok(self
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
            .await?)
    }
}

fn given(passphrase: Option<String>) -> Option<Passphrase> {
    passphrase.filter(|p| !p.is_empty()).map(Passphrase::new)
}
