//! Verifying an archive without changing anything.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

use crate::archive_read::{Limits, ReadOutcome, read_archive};
use crate::control::{Control, Phase, Progress};
use crate::crypto::Passphrase;
use crate::dbfile::{DatabaseCheck, check_database, open_read_only, row_counts};
use crate::error::{BackupError, BackupResult};
use crate::fsutil::RemoveOnDrop;
use crate::manifest::Manifest;
use crate::paths::EntryKind;
use crate::schema::{SchemaCompatibility, applied_migrations, compatibility_with_build};

/// What a successful verification established.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VerifyReport {
    pub archive_path: PathBuf,
    pub archive_size: u64,
    /// SHA-256 of the archive file.
    pub archive_sha256: String,
    pub encrypted: bool,
    pub manifest: Manifest,
    /// Entries (database copy and data files) whose size and SHA-256 matched the manifest.
    pub files_verified: u64,
    pub bytes_verified: u64,
    /// SQLite's integrity and foreign-key checks of the contained database (always clean in a report).
    pub database: DatabaseCheck,
    /// Whether the archive file's SHA-256 was also compared with the
    /// descriptor written next to it at backup time (`false`: no matching
    /// descriptor was found, e.g. the archive was copied without it).
    pub descriptor_checked: bool,
    /// How the contained database's schema relates to the running build.
    /// Verification succeeds for a newer schema too; restoring refuses it.
    pub compatibility: SchemaCompatibility,
}

/// Fully verify `archive`:
///
/// 1. structure - container, entry names and types, manifest, manifest digest;
/// 2. every hash - each entry against the manifest, in one streaming pass;
/// 3. the contained database - extracted to a private temporary file under
///    `work_dir`, opened read-only, `PRAGMA integrity_check`,
///    `PRAGMA foreign_key_check`, applied migrations and per-table row counts
///    compared with the manifest;
/// 4. schema compatibility with the running build (reported, not enforced);
/// 5. when the archive's descriptor file is present, the SHA-256 of the whole
///    archive file against the value recorded when the backup was made.
///
/// Steps 1-3 cover every byte of the archived *content*. Step 5 additionally
/// covers the container bit for bit. Without a descriptor, a change to a bit
/// of an unencrypted archive that the compression format itself ignores
/// (padding, or a redundant bit of the compressed encoding) cannot be
/// noticed, because such an archive still decompresses to exactly the same
/// bytes, and it is the decompressed stream of which every byte is checked.
/// Encrypted archives are authenticated in full either way.
///
/// Nothing outside `work_dir` is written and the temporary copy is removed
/// before returning. Any failure is an error; a report means the archive is
/// sound.
pub async fn verify_archive(
    archive: &Path,
    passphrase: Option<&Passphrase>,
    work_dir: &Path,
    limits: &Limits,
    control: &Control,
) -> BackupResult<VerifyReport> {
    std::fs::create_dir_all(work_dir)
        .map_err(|e| BackupError::io_at("create directory", work_dir, e))?;
    let scratch =
        RemoveOnDrop::dir(work_dir.join(format!("verify-{}", uuid::Uuid::now_v7().simple())));
    std::fs::create_dir_all(scratch.path())
        .map_err(|e| BackupError::io_at("create directory", scratch.path(), e))?;
    let db_copy = scratch.path().join("americanai.db");

    let outcome = {
        let archive = archive.to_path_buf();
        let passphrase = passphrase.cloned();
        let limits = *limits;
        let control = control.clone();
        let db_copy = db_copy.clone();
        run_blocking(move || {
            let mut route =
                |kind: &EntryKind| Ok(matches!(kind, EntryKind::Database).then(|| db_copy.clone()));
            read_archive(
                &archive,
                passphrase.as_ref(),
                &limits,
                &mut route,
                Phase::VerifyArchive,
                &control,
            )
        })
        .await?
    };

    let descriptor_checked = match crate::catalog::read_descriptor(archive)? {
        Some(descriptor) if descriptor.archive_sha256 != outcome.archive_sha256 => {
            return Err(BackupError::HashMismatch {
                entry: "the archive file (compared with its descriptor)".into(),
                expected: descriptor.archive_sha256,
                actual: outcome.archive_sha256,
            });
        }
        Some(_) => true,
        None => false,
    };

    control.report(Progress::phase(Phase::CheckDatabase));
    let (database, compatibility) = check_database_copy(&db_copy, &outcome.manifest).await?;
    let ReadOutcome {
        manifest,
        archive_sha256,
        archive_size,
        encrypted,
        files_verified,
        bytes_verified,
    } = outcome;
    Ok(VerifyReport {
        archive_path: archive.to_path_buf(),
        archive_size,
        archive_sha256,
        encrypted,
        manifest,
        files_verified,
        bytes_verified,
        database,
        descriptor_checked,
        compatibility,
    })
}

/// Open an extracted database copy read-only and hold it against its manifest.
pub(crate) async fn check_database_copy(
    db_copy: &Path,
    manifest: &Manifest,
) -> BackupResult<(DatabaseCheck, SchemaCompatibility)> {
    let pool = open_read_only(db_copy).await.map_err(|e| {
        BackupError::DatabaseCheckFailed(format!("the database copy cannot be opened: {e}"))
    })?;
    let result = async {
        let check = check_database(&pool)
            .await
            .map_err(|e| BackupError::DatabaseCheckFailed(e.to_string()))?;
        if !check.is_ok() {
            return Err(BackupError::DatabaseCheckFailed(check.describe()));
        }
        let applied = applied_migrations(&pool).await?;
        if applied != manifest.schema {
            return Err(BackupError::DatabaseCheckFailed(
                "the applied migrations differ from the manifest's schema list".into(),
            ));
        }
        let counts = row_counts(&pool)
            .await
            .map_err(|e| BackupError::DatabaseCheckFailed(e.to_string()))?;
        if counts != manifest.row_counts {
            let differing: Vec<&String> = counts
                .keys()
                .chain(manifest.row_counts.keys())
                .filter(|t| counts.get(*t) != manifest.row_counts.get(*t))
                .take(5)
                .collect();
            return Err(BackupError::DatabaseCheckFailed(format!(
                "row counts differ from the manifest for {differing:?}"
            )));
        }
        Ok((check, compatibility_with_build(&applied)))
    }
    .await;
    pool.close().await;
    result
}

/// Run blocking archive work off the async executor.
pub(crate) async fn run_blocking<T, F>(work: F) -> BackupResult<T>
where
    F: FnOnce() -> BackupResult<T> + Send + 'static,
    T: Send + 'static,
{
    match tokio::task::spawn_blocking(work).await {
        Ok(result) => result,
        Err(e) => Err(BackupError::Internal(format!(
            "background task failed: {e}"
        ))),
    }
}
