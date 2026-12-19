//! The first half of a restore: describing it, and staging a verified
//! replacement next to the live data.
//!
//! Restoring replaces the user's companies, employees, memories and history,
//! so it is deliberately not one call:
//!
//! 1. [`describe_restore`] fully verifies the archive and returns a
//!    [`RestoreDescription`] of exactly what would be replaced. The service
//!    wraps it in a [`crate::service::RestorePlan`] carrying a one-time
//!    confirmation token.
//! 2. [`stage_restore`] (reached only with that token) extracts the archive
//!    into staging folders beside the targets, verifies every byte again,
//!    checks the staged database, migrates it forward if it is older, and
//!    writes the pending-restore marker. The live data is still untouched.
//! 3. [`crate::apply::apply_staged_at_startup`] swaps it in, before the
//!    database is opened.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use crate::apply::{
    DB_COMPANION_SUFFIXES, PendingRestore, PendingState, SwapItem, pending_marker_path,
    remove_restore_dir, write_pending,
};
use crate::archive_read::{Limits, read_archive};
use crate::control::{Control, Phase, Progress};
use crate::crypto::Passphrase;
use crate::dbfile::{check_database, checkpoint_and_close, open_existing, open_read_only};
use crate::error::{BackupError, BackupResult};
use crate::fsutil::{dir_stats, exists, sha256_file};
use crate::layout::{DataLayout, absolute};
use crate::manifest::{BackupKind, Manifest};
use crate::marker_key::MarkerKey;
use crate::paths::{EntryKind, INTERNAL_DIR_NAMES, ROOTS_PREFIX};
use crate::schema::{
    SchemaCompatibility, applied_migrations, build_migrations, compatibility_with_build,
    migrate_forward,
};
use crate::secrets::SecretReference;
use crate::verify::{check_database_copy, run_blocking, verify_archive};

/// The database file a restore would replace.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DatabaseReplacement {
    pub target: PathBuf,
    /// Whether a database currently exists there.
    pub exists: bool,
    pub current_bytes: u64,
    pub incoming_bytes: u64,
}

/// A data root a restore would replace **entirely** with the archive's copy.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RootReplacement {
    pub name: String,
    pub target: PathBuf,
    pub exists: bool,
    pub current_files: u64,
    pub current_bytes: u64,
    pub incoming_files: u64,
    pub incoming_bytes: u64,
    /// Patterns that were excluded when the backup was made. Matching content
    /// is not in the archive, so it will be absent after the restore (the
    /// replaced folder is kept until `remove_previous_state`).
    pub excluded_patterns: Vec<String>,
}

/// Exactly what a restore of one archive into one layout would do.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RestoreDescription {
    pub archive_path: PathBuf,
    pub archive_size: u64,
    /// SHA-256 of the archive as verified; staging refuses a file that differs.
    pub archive_sha256: String,
    pub encrypted: bool,
    pub backup_id: String,
    pub backup_kind: BackupKind,
    pub backup_created_at: DateTime<Utc>,
    /// Version of the application that made the backup.
    pub backup_app_version: String,
    /// `Same` or `OlderMigratable`; anything else is refused before a plan exists.
    pub compatibility: SchemaCompatibility,
    pub database: DatabaseReplacement,
    pub roots: Vec<RootReplacement>,
    /// Roots of the layout that the archive does not contain; they are left untouched.
    pub roots_left_untouched: Vec<String>,
    /// Roots in the archive that this layout has no place for; they are not restored.
    pub archive_roots_not_restored: Vec<String>,
    /// Rows per table in the archive's database.
    pub incoming_row_counts: BTreeMap<String, i64>,
    /// Credentials the restored database refers to. None of their values are in the archive.
    pub secret_refs: Vec<SecretReference>,
    pub warnings: Vec<String>,
}

/// Verify `archive` completely and describe what restoring it into `layout`
/// would replace. Refuses archives whose schema is newer than, or
/// incompatible with, the running build. Changes nothing.
pub async fn describe_restore(
    archive: &Path,
    passphrase: Option<&Passphrase>,
    layout: &DataLayout,
    work_dir: &Path,
    limits: &Limits,
    control: &Control,
) -> BackupResult<RestoreDescription> {
    layout.validate()?;
    let report = verify_archive(archive, passphrase, work_dir, limits, control).await?;
    report.compatibility.require_restorable()?;
    let manifest = &report.manifest;

    let current_db_bytes = match fs::metadata(&layout.db_path) {
        Ok(m) => Some(m.len()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(BackupError::io_at("inspect", &layout.db_path, e)),
    };
    let mut warnings = Vec::new();
    let mut roots = Vec::new();
    let mut archive_roots_not_restored = Vec::new();
    for root in &manifest.roots {
        let Some(target) = layout.root(&root.name) else {
            if root.present {
                archive_roots_not_restored.push(root.name.clone());
            }
            continue;
        };
        if !root.present {
            continue;
        }
        let target_exists = target.path.is_dir();
        let (current_files, current_bytes) = if target_exists {
            dir_stats(&target.path).map_err(|e| BackupError::io_at("inspect", &target.path, e))?
        } else {
            (0, 0)
        };
        if !root.exclude.is_empty() {
            warnings.push(format!(
                "data root {:?} was backed up without content matching {:?}; that content will be absent after the restore",
                root.name, root.exclude
            ));
        }
        roots.push(RootReplacement {
            name: root.name.clone(),
            target: target.path.clone(),
            exists: target_exists,
            current_files,
            current_bytes,
            incoming_files: root.file_count,
            incoming_bytes: root.total_bytes,
            excluded_patterns: root.exclude.clone(),
        });
    }
    let roots_left_untouched: Vec<String> = layout
        .roots
        .iter()
        .filter(|r| !manifest.root(&r.name).is_some_and(|m| m.present))
        .map(|r| r.name.clone())
        .collect();
    if !manifest.skipped.is_empty() {
        warnings.push(format!(
            "{} file(s) could not be included when this backup was made",
            manifest.skipped.len()
        ));
    }
    if let SchemaCompatibility::OlderMigratable { pending } = &report.compatibility {
        warnings.push(format!("the backup is from an older version; {} schema migration(s) will be applied to the restored database", pending.len()));
    }
    if !manifest.secret_refs.is_empty() {
        warnings.push(format!(
            "{} stored credential(s) are not part of any backup and may need to be entered again",
            manifest.secret_refs.len()
        ));
    }

    Ok(RestoreDescription {
        archive_path: archive.to_path_buf(),
        archive_size: report.archive_size,
        archive_sha256: report.archive_sha256,
        encrypted: report.encrypted,
        backup_id: manifest.backup_id.clone(),
        backup_kind: manifest.kind,
        backup_created_at: manifest.created_at,
        backup_app_version: manifest.app_version.clone(),
        compatibility: report.compatibility,
        database: DatabaseReplacement {
            target: layout.db_path.clone(),
            exists: current_db_bytes.is_some(),
            current_bytes: current_db_bytes.unwrap_or(0),
            incoming_bytes: manifest.database.size,
        },
        roots,
        roots_left_untouched,
        archive_roots_not_restored,
        incoming_row_counts: manifest.row_counts.clone(),
        secret_refs: manifest.secret_refs.clone(),
        warnings,
    })
}

/// A restore that is staged, verified and waiting for the next start.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StagedRestore {
    pub restore_id: String,
    /// The marker file `apply_staged_at_startup` will act on.
    pub marker_path: PathBuf,
    /// The automatic backup of the current state, taken before staging.
    pub safety_backup: Option<PathBuf>,
    /// Labels of what will be replaced (`database`, `root:<name>`).
    pub will_replace: Vec<String>,
    /// Schema migrations that were applied to the staged database.
    pub migrated: Vec<i64>,
    pub secret_refs: Vec<SecretReference>,
    /// Things the user should know (for example: no safety backup could be made).
    pub warnings: Vec<String>,
}

pub(crate) struct StageInput<'a> {
    pub description: &'a RestoreDescription,
    pub passphrase: Option<&'a Passphrase>,
    pub layout: &'a DataLayout,
    pub safety_backup: Option<PathBuf>,
    pub limits: &'a Limits,
    pub marker_key: &'a MarkerKey,
}

/// Extract, verify and prepare the replacement described by
/// `input.description`. On any failure everything staged is removed and the
/// live data has not been touched.
pub(crate) async fn stage_restore(
    input: StageInput<'_>,
    control: &Control,
) -> BackupResult<StagedRestore> {
    let layout = input.layout;
    layout.validate()?;
    let marker_path = pending_marker_path(&layout.db_path);
    if exists(&marker_path) {
        return Err(BackupError::RestoreAlreadyPending {
            marker: marker_path,
        });
    }
    let description = input.description;
    let restore_id = uuid::Uuid::now_v7().simple().to_string();

    // Staging folders sit beside each target so the final swap is a rename on one volume.
    let db_target = absolute(&layout.db_path)?;
    let db_file_name = db_target
        .file_name()
        .ok_or_else(|| BackupError::Invalid("database path has no file name".into()))?
        .to_os_string();
    let mut staging_dirs: BTreeSet<PathBuf> = BTreeSet::new();
    let mut staging_for = |target: &Path| -> BackupResult<PathBuf> {
        let parent = target.parent().ok_or_else(|| {
            BackupError::Invalid(format!("{} has no parent directory", target.display()))
        })?;
        let dir = parent.join(INTERNAL_DIR_NAMES[0]).join(&restore_id);
        staging_dirs.insert(dir.clone());
        Ok(dir)
    };
    let db_base = staging_for(&db_target)?.join("db");
    let mut items = vec![SwapItem {
        label: "database".into(),
        target: db_target.clone(),
        staged: db_base.join("staged").join(&db_file_name),
        previous: db_base.join("previous").join(&db_file_name),
        companions: DB_COMPANION_SUFFIXES
            .iter()
            .map(|s| s.to_string())
            .collect(),
        original_present: None,
    }];
    let mut root_staging: BTreeMap<String, PathBuf> = BTreeMap::new();
    for root in &description.roots {
        let target = absolute(
            &layout
                .root(&root.name)
                .ok_or_else(|| BackupError::Invalid(format!("unknown data root {:?}", root.name)))?
                .path,
        )?;
        let base = staging_for(&target)?.join(format!("root-{}", root.name));
        root_staging.insert(root.name.clone(), base.join("staged"));
        items.push(SwapItem {
            label: format!("root:{}", root.name),
            target,
            staged: base.join("staged"),
            previous: base.join("previous"),
            companions: Vec::new(),
            original_present: None,
        });
    }
    let staging_dirs: Vec<PathBuf> = staging_dirs.into_iter().collect();
    for dir in &staging_dirs {
        if exists(dir) {
            return Err(BackupError::Internal(format!(
                "staging folder {} already exists",
                dir.display()
            )));
        }
    }

    let staged = stage_inner(
        &input,
        &restore_id,
        &items,
        &root_staging,
        &staging_dirs,
        control,
    )
    .await;
    match staged {
        Ok(result) => Ok(result),
        Err(e) => {
            for dir in &staging_dirs {
                if let Err(cleanup) = remove_restore_dir(dir) {
                    tracing::warn!(path = %dir.display(), error = %cleanup, "could not remove staged restore data");
                }
            }
            Err(e)
        }
    }
}

async fn stage_inner(
    input: &StageInput<'_>,
    restore_id: &str,
    items: &[SwapItem],
    root_staging: &BTreeMap<String, PathBuf>,
    staging_dirs: &[PathBuf],
    control: &Control,
) -> BackupResult<StagedRestore> {
    let description = input.description;
    let staged_db = items[0].staged.clone();
    for item in items {
        let dir = if item.label == "database" {
            item.staged.parent().unwrap_or(&item.staged)
        } else {
            item.staged.as_path()
        };
        fs::create_dir_all(dir).map_err(|e| BackupError::io_at("create directory", dir, e))?;
    }

    // 1. Extract while verifying every hash.
    let outcome = {
        let archive = description.archive_path.clone();
        let passphrase = input.passphrase.cloned();
        let limits = *input.limits;
        let control = control.clone();
        let staged_db = staged_db.clone();
        let root_staging = root_staging.clone();
        run_blocking(move || {
            let mut route = |kind: &EntryKind| -> BackupResult<Option<PathBuf>> {
                Ok(match kind {
                    EntryKind::Database => Some(staged_db.clone()),
                    EntryKind::RootFile { root, rel } => {
                        root_staging.get(root).map(|base| join_validated(base, rel))
                    }
                    EntryKind::Manifest | EntryKind::ManifestDigest => None,
                })
            };
            read_archive(
                &archive,
                passphrase.as_ref(),
                &limits,
                &mut route,
                Phase::Extract,
                &control,
            )
        })
        .await?
    };
    if outcome.archive_sha256 != description.archive_sha256 {
        return Err(BackupError::ConfirmationRejected(
            "the archive changed after the restore plan was made".into(),
        ));
    }
    let manifest = outcome.manifest;
    finish_roots(&manifest, root_staging)?;
    control.check()?;

    // 2. The staged database: same checks as verification, on the bytes that will go live.
    control.report(Progress::phase(Phase::CheckDatabase));
    let (_, compatibility) = check_database_copy(&staged_db, &manifest).await?;
    compatibility.require_restorable()?;

    // 3. Bring an older database up to this build's schema, while it is still only staged.
    let mut migrated = Vec::new();
    if let SchemaCompatibility::OlderMigratable { pending } = &compatibility {
        control.report(Progress::phase(Phase::Migrate));
        let pool = open_existing(&staged_db).await?;
        let result = async {
            migrate_forward(&pool).await?;
            let after = applied_migrations(&pool).await?;
            if compatibility_with_build(&after) != SchemaCompatibility::Same
                || after != build_migrations()
            {
                return Err(BackupError::MigrationFailed(
                    "the migrated database does not match this build's schema".into(),
                ));
            }
            let check = check_database(&pool).await?;
            if !check.is_ok() {
                return Err(BackupError::MigrationFailed(format!(
                    "the migrated database failed its checks: {}",
                    check.describe()
                )));
            }
            Ok(())
        }
        .await;
        match result {
            Ok(()) => checkpoint_and_close(pool, &staged_db).await?,
            Err(e) => {
                pool.close().await;
                return Err(e);
            }
        }
        // The migrated file is what goes live: check it once more, cold and read-only.
        let cold = open_read_only(&staged_db).await?;
        let check = check_database(&cold).await;
        cold.close().await;
        let check = check?;
        if !check.is_ok() {
            return Err(BackupError::MigrationFailed(format!(
                "the migrated database failed its checks: {}",
                check.describe()
            )));
        }
        migrated = pending.clone();
    }
    for suffix in DB_COMPANION_SUFFIXES {
        let side = crate::fsutil::sibling_with_suffix(&staged_db, suffix);
        if exists(&side) {
            return Err(BackupError::Internal(format!(
                "unexpected {} beside the staged database",
                side.display()
            )));
        }
    }

    // 4. Pin the staged database's content and publish the marker.
    control.report(Progress::phase(Phase::Finalize));
    control.check()?;
    let (staged_db_sha256, _) = {
        let staged_db = staged_db.clone();
        let control = control.clone();
        run_blocking(move || sha256_file(&staged_db, &control)).await?
    };
    for dir in staging_dirs {
        crate::fsutil::sync_dir(dir).map_err(|e| BackupError::io_at("sync directory", dir, e))?;
    }
    let marker = PendingRestore {
        version: PendingRestore::new_version(),
        restore_id: restore_id.to_string(),
        state: PendingState::Staged,
        staged_at: aai_core::now(),
        archive_path: description.archive_path.clone(),
        archive_sha256: description.archive_sha256.clone(),
        backup_id: manifest.backup_id.clone(),
        backup_created_at: manifest.created_at,
        safety_backup: input.safety_backup.clone(),
        items: items.to_vec(),
        staging_dirs: staging_dirs.to_vec(),
        staged_db_sha256,
        migrated: migrated.clone(),
        secret_refs: manifest.secret_refs.clone(),
    };
    if exists(&pending_marker_path(&input.layout.db_path)) {
        return Err(BackupError::RestoreAlreadyPending {
            marker: pending_marker_path(&input.layout.db_path),
        });
    }
    write_pending(&input.layout.db_path, input.marker_key, &marker)?;

    Ok(StagedRestore {
        restore_id: restore_id.to_string(),
        marker_path: pending_marker_path(&input.layout.db_path),
        safety_backup: input.safety_backup.clone(),
        will_replace: items.iter().map(|i| i.label.clone()).collect(),
        migrated,
        secret_refs: manifest.secret_refs,
        warnings: Vec::new(),
    })
}

/// `base` joined with an already validated `/`-separated relative path.
fn join_validated(base: &Path, rel: &str) -> PathBuf {
    let mut path = base.to_path_buf();
    for component in rel.split('/') {
        path.push(component);
    }
    path
}

/// Recreate recorded empty directories and file modification times in the staged roots.
fn finish_roots(manifest: &Manifest, root_staging: &BTreeMap<String, PathBuf>) -> BackupResult<()> {
    let locate = |archive_path: &str| -> Option<PathBuf> {
        let rest = archive_path.strip_prefix(ROOTS_PREFIX)?;
        let (root, rel) = rest.split_once('/')?;
        root_staging.get(root).map(|base| join_validated(base, rel))
    };
    for dir in &manifest.empty_dirs {
        if let Some(path) = locate(dir) {
            fs::create_dir_all(&path)
                .map_err(|e| BackupError::io_at("create directory", &path, e))?;
        }
    }
    for file in &manifest.files {
        if let (Some(path), Some(modified)) = (locate(&file.path), file.modified) {
            let handle = fs::OpenOptions::new()
                .write(true)
                .open(&path)
                .map_err(|e| BackupError::io_at("open", &path, e))?;
            handle
                .set_modified(modified.into())
                .map_err(|e| BackupError::io_at("set modification time of", &path, e))?;
        }
    }
    Ok(())
}
