//! The confirmation gate in front of a restore.
//!
//! [`RestoreManager`] needs no open database, so it also works when the live
//! database is damaged or cannot be migrated - the situation a restore exists
//! for. [`crate::service::BackupService`] wraps one and adds logging.

use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sqlx::SqlitePool;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use crate::apply::{PendingRestore, pending_marker_path, read_pending};
use crate::archive_read::Limits;
use crate::backup::{BackupOptions, BackupReport, CreateContext, create_backup, work_dir_for};
use crate::control::{Clock, Control, SystemClock};
use crate::crypto::Passphrase;
use crate::dbfile::open_existing;
use crate::error::{BackupError, BackupResult};
use crate::fsutil::{exists, finish_hex};
use crate::layout::DataLayout;
use crate::manifest::BackupKind;
use crate::marker_key::MarkerKey;
use crate::restore::{
    RestoreDescription, StageInput, StagedRestore, describe_restore, stage_restore,
};

/// Folder beside the database for the safety backups taken before a restore.
pub const SAFETY_DIR_NAME: &str = "safety-backups";

/// Where things are, and the limits applied to archives that are read.
#[derive(Debug, Clone)]
pub struct BackupConfig {
    pub layout: DataLayout,
    /// Folder for the automatic safety backups taken before a restore.
    pub safety_dir: PathBuf,
    /// Private scratch folder (database snapshots, verification copies).
    pub work_dir: PathBuf,
    pub limits: Limits,
    /// How long a restore plan's confirmation token stays valid.
    pub plan_ttl: Duration,
    /// Signs the restore marker written when a restore is staged; the same
    /// key must be passed to [`crate::apply_staged_at_startup`].
    pub marker_key: MarkerKey,
}

impl BackupConfig {
    /// Defaults: safety backups in `<database folder>/safety-backups`,
    /// scratch space in `<database folder>/.aai-backup-work`, plans valid for
    /// fifteen minutes.
    pub fn new(layout: DataLayout, marker_key: MarkerKey) -> BackupResult<Self> {
        layout.validate()?;
        let db_dir = layout.db_dir()?.to_path_buf();
        Ok(Self {
            safety_dir: db_dir.join(SAFETY_DIR_NAME),
            work_dir: work_dir_for(&db_dir),
            limits: Limits::default(),
            plan_ttl: Duration::minutes(15),
            marker_key,
            layout,
        })
    }
}

/// A verified description of a restore plus the token that authorises it.
///
/// The UI must show `description` to the user and pass `confirmation_token`
/// to `stage_restore` only after they agree. The token is valid once, until
/// `expires_at`, for exactly this archive (by content hash) and this layout.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RestorePlan {
    pub confirmation_token: String,
    pub expires_at: DateTime<Utc>,
    #[serde(flatten)]
    pub description: RestoreDescription,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StageOptions {
    /// Proceed even if the automatic safety backup of the current state
    /// cannot be made (for example because the current database is the thing
    /// that is damaged). Without this, a failed safety backup aborts the
    /// restore. The replaced data is kept on disk by the swap either way.
    pub allow_without_safety_backup: bool,
}

struct Planned {
    description: RestoreDescription,
    expires_at: DateTime<Utc>,
}

/// Plans and stages restores. Holds the outstanding confirmation tokens in
/// memory only: they do not survive a restart.
#[derive(Clone)]
pub struct RestoreManager {
    config: Arc<BackupConfig>,
    clock: Arc<dyn Clock>,
    plans: Arc<Mutex<HashMap<String, Planned>>>,
}

impl RestoreManager {
    pub fn new(config: BackupConfig) -> BackupResult<Self> {
        config.layout.validate()?;
        Ok(Self {
            config: Arc::new(config),
            clock: Arc::new(SystemClock),
            plans: Arc::default(),
        })
    }

    pub fn with_clock(mut self, clock: Arc<dyn Clock>) -> Self {
        self.clock = clock;
        self
    }

    pub fn config(&self) -> &BackupConfig {
        &self.config
    }

    fn plans(&self) -> BackupResult<std::sync::MutexGuard<'_, HashMap<String, Planned>>> {
        self.plans
            .lock()
            .map_err(|_| BackupError::Internal("restore plan store is poisoned".into()))
    }

    /// Step 1 of a restore: verify the archive completely and describe what
    /// restoring it would replace. Nothing is changed. Fails for archives
    /// that are damaged, need a (different) passphrase, or come from a newer
    /// or incompatible schema.
    pub async fn plan_restore(
        &self,
        archive: &Path,
        passphrase: Option<&Passphrase>,
        control: &Control,
    ) -> BackupResult<RestorePlan> {
        let description = describe_restore(
            archive,
            passphrase,
            &self.config.layout,
            &self.config.work_dir,
            &self.config.limits,
            control,
        )
        .await?;
        let now = self.clock.now();
        let expires_at = now + self.config.plan_ttl;
        let token = new_token(&description.archive_sha256);
        let mut plans = self.plans()?;
        plans.retain(|_, p| p.expires_at > now);
        plans.insert(
            token.clone(),
            Planned {
                description: description.clone(),
                expires_at,
            },
        );
        Ok(RestorePlan {
            confirmation_token: token,
            expires_at,
            description,
        })
    }

    /// Step 2 of a restore: with the token from [`Self::plan_restore`], take a
    /// safety backup of the current state and stage the verified replacement.
    /// The live data is **not** modified; step 3 is
    /// [`crate::apply::apply_staged_at_startup`] on the next start.
    ///
    /// `live_db` is the application's open pool, used for the safety backup.
    /// Pass `None` when the database is not open (it is then opened directly
    /// for the copy, if the file exists).
    ///
    /// The token is consumed by this call whether it succeeds or not.
    pub async fn stage_restore(
        &self,
        confirmation_token: &str,
        passphrase: Option<&Passphrase>,
        live_db: Option<&SqlitePool>,
        options: StageOptions,
        control: &Control,
    ) -> BackupResult<StagedRestore> {
        let planned = self.plans()?.remove(confirmation_token);
        let Some(planned) = planned else {
            return Err(BackupError::ConfirmationRejected(
                "unknown or already used confirmation token; call plan_restore first".into(),
            ));
        };
        if planned.expires_at <= self.clock.now() {
            return Err(BackupError::ConfirmationRejected(
                "the restore plan has expired; call plan_restore again".into(),
            ));
        }
        let layout = &self.config.layout;
        let marker = pending_marker_path(&layout.db_path);
        if exists(&marker) {
            return Err(BackupError::RestoreAlreadyPending { marker });
        }

        // Always protect the current state first.
        let mut warnings = Vec::new();
        let safety = match self
            .safety_backup(&planned.description, live_db, control)
            .await
        {
            Ok(Some(report)) => Some(report.path),
            Ok(None) => {
                warnings.push(
                    "there is no current database, so no safety backup was needed".to_string(),
                );
                None
            }
            Err(BackupError::Cancelled) => return Err(BackupError::Cancelled),
            Err(e) if options.allow_without_safety_backup => {
                tracing::warn!(error = %e, "safety backup failed; continuing as explicitly allowed");
                warnings.push(format!(
                    "no safety backup of the current state could be made: {e}"
                ));
                None
            }
            Err(e) => return Err(e),
        };

        let input = StageInput {
            description: &planned.description,
            passphrase,
            layout,
            marker_key: &self.config.marker_key,
            safety_backup: safety,
            limits: &self.config.limits,
        };
        let mut staged = stage_restore(input, control).await?;
        staged.warnings = warnings;
        Ok(staged)
    }

    /// The database plus exactly the roots the restore will replace.
    async fn safety_backup(
        &self,
        description: &RestoreDescription,
        live_db: Option<&SqlitePool>,
        control: &Control,
    ) -> BackupResult<Option<BackupReport>> {
        let layout = &self.config.layout;
        let options = BackupOptions::new(BackupKind::Safety, &self.config.safety_dir)
            .only_roots(description.roots.iter().map(|r| r.name.clone()));
        let now = self.clock.now();
        match live_db {
            Some(pool) => {
                let ctx = CreateContext {
                    pool,
                    roots: &layout.roots,
                    work_dir: &self.config.work_dir,
                    now,
                };
                create_backup(ctx, &options, control).await.map(Some)
            }
            None if !layout.db_path.is_file() => Ok(None),
            None => {
                let pool = open_existing(&layout.db_path).await?;
                let ctx = CreateContext {
                    pool: &pool,
                    roots: &layout.roots,
                    work_dir: &self.config.work_dir,
                    now,
                };
                let result = create_backup(ctx, &options, control).await;
                pool.close().await;
                result.map(Some)
            }
        }
    }

    /// The staged restore waiting for the next start, if any.
    pub fn pending_restore(&self) -> BackupResult<Option<PendingRestore>> {
        read_pending(&self.config.layout.db_path, &self.config.marker_key)
    }

    /// Drop a staged restore that has not been applied.
    pub fn cancel_staged_restore(&self) -> BackupResult<()> {
        crate::apply::cancel_staged_restore(&self.config.layout.db_path, &self.config.marker_key)
    }
}

/// An unguessable single-use token. It is a procedural gate (the plan must
/// have been produced and shown first), not a cryptographic credential.
fn new_token(archive_sha256: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(uuid::Uuid::new_v4().as_bytes());
    hasher.update(uuid::Uuid::new_v4().as_bytes());
    hasher.update(archive_sha256.as_bytes());
    finish_hex(hasher)
}
