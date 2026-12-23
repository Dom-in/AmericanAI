//! Creating backups.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;
use std::path::{Path, PathBuf};

use crate::archive_read::Limits;
use crate::archive_write::{ArchiveInput, PARTIAL_SUFFIX, write_archive};
use crate::catalog::{
    ArchiveDescriptor, DESCRIPTOR_FORMAT, DESCRIPTOR_VERSION, archive_file_name, descriptor_path,
    write_descriptor,
};
use crate::control::{Control, Phase, Progress};
use crate::crypto::Passphrase;
use crate::dbfile::{check_database, open_existing, open_read_only, row_counts, snapshot_into};
use crate::error::{BackupError, BackupResult};
use crate::fsutil::{RemoveOnDrop, remove_file_if_exists};
use crate::layout::DataRoot;
use crate::manifest::{ARCHIVE_EXTENSION, BackupKind, RootManifest, SkippedEntry};
use crate::schema::{SchemaCompatibility, applied_migrations, compatibility_with_build};
use crate::secrets::{SecretFinding, SecretReference, inspect};
use crate::verify::{run_blocking, verify_archive};

/// Version of the application build, recorded in manifests.
pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Debug, Clone)]
pub struct BackupOptions {
    pub kind: BackupKind,
    /// Folder the archive is written to (created if missing).
    pub destination_dir: PathBuf,
    /// Encrypt the archive with this passphrase. `None` writes a plain archive.
    pub passphrase: Option<Passphrase>,
    /// Names of the data roots to include; `None` includes every root of the layout.
    pub include_roots: Option<Vec<String>>,
    /// Scan text columns for values that look like credentials and warn about them.
    pub scan_for_secrets: bool,
    /// Read the finished archive back and verify it completely. A backup
    /// that fails this is deleted and the operation fails.
    pub verify_after: bool,
    /// Fail (instead of skipping and reporting) when a data file cannot be
    /// read or changes while it is being read.
    pub strict_files: bool,
}

impl BackupOptions {
    pub fn new(kind: BackupKind, destination_dir: impl Into<PathBuf>) -> Self {
        Self {
            kind,
            destination_dir: destination_dir.into(),
            passphrase: None,
            include_roots: None,
            scan_for_secrets: true,
            verify_after: true,
            strict_files: false,
        }
    }

    pub fn encrypted_with(mut self, passphrase: Passphrase) -> Self {
        self.passphrase = Some(passphrase);
        self
    }

    pub fn only_roots<I, S>(mut self, names: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.include_roots = Some(names.into_iter().map(Into::into).collect());
        self
    }
}

/// What a finished backup contains and what the user should know about it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupReport {
    pub backup_id: String,
    pub kind: BackupKind,
    /// The archive file.
    pub path: PathBuf,
    /// The plain-text descriptor next to it (see [`crate::catalog`]).
    pub descriptor_path: PathBuf,
    pub size_bytes: u64,
    pub archive_sha256: String,
    pub encrypted: bool,
    pub created_at: DateTime<Utc>,
    pub finished_at: DateTime<Utc>,
    /// Whether the finished archive was read back and fully verified.
    pub verified: bool,
    pub app_version: String,
    /// Highest applied schema migration of the archived database.
    pub schema_version: Option<i64>,
    pub database_bytes: u64,
    /// Number of data-root files in the archive.
    pub file_count: u64,
    /// Uncompressed size of everything archived.
    pub content_bytes: u64,
    pub roots: Vec<RootManifest>,
    /// Number of files/directories left out by exclusion patterns.
    pub excluded_count: u64,
    /// Files that could not be included.
    pub skipped: Vec<SkippedEntry>,
    /// Secret references present in the database (values are never archived).
    pub secret_refs: Vec<SecretReference>,
    /// Text that looks like a credential and is therefore inside this backup.
    pub secret_findings: Vec<SecretFinding>,
    /// Human-readable warnings derived from the above.
    pub warnings: Vec<String>,
}

pub(crate) struct CreateContext<'a> {
    /// Connection pool of the database to back up (live or freshly opened).
    pub pool: &'a SqlitePool,
    pub roots: &'a [DataRoot],
    /// Private scratch folder for the plaintext database snapshot. Kept apart
    /// from the destination so an encrypted backup never puts plaintext there.
    pub work_dir: &'a Path,
    pub now: DateTime<Utc>,
}

pub(crate) async fn create_backup(
    ctx: CreateContext<'_>,
    options: &BackupOptions,
    control: &Control,
) -> BackupResult<BackupReport> {
    control.check()?;
    if let Some(p) = &options.passphrase {
        p.require_strong_enough()?;
    }
    let roots: Vec<DataRoot> = match &options.include_roots {
        None => ctx.roots.to_vec(),
        Some(names) => {
            let mut selected = Vec::with_capacity(names.len());
            for name in names {
                let root =
                    ctx.roots.iter().find(|r| &r.name == name).ok_or_else(|| {
                        BackupError::Invalid(format!("unknown data root {name:?}"))
                    })?;
                selected.push(root.clone());
            }
            selected
        }
    };
    std::fs::create_dir_all(ctx.work_dir)
        .map_err(|e| BackupError::io_at("create directory", ctx.work_dir, e))?;
    std::fs::create_dir_all(&options.destination_dir)
        .map_err(|e| BackupError::io_at("create directory", &options.destination_dir, e))?;

    let backup_id = uuid::Uuid::now_v7().to_string();
    let created_at = ctx.now;

    // 1. Consistent snapshot, taken by SQLite itself.
    control.report(Progress::phase(Phase::SnapshotDatabase));
    let snapshot = RemoveOnDrop::file(ctx.work_dir.join(format!("snapshot-{backup_id}.db")));
    snapshot_into(ctx.pool, snapshot.path()).await?;
    control.check()?;

    // 2. Check the snapshot and describe it. Everything below reads the
    //    private copy, never the live database.
    control.report(Progress::phase(Phase::CheckDatabase));
    let copy = open_read_only(snapshot.path()).await?;
    let described = async {
        let check = check_database(&copy).await?;
        if !check.is_ok() {
            return Err(BackupError::SourceDatabaseCorrupt(check.describe()));
        }
        let schema = applied_migrations(&copy).await?;
        let counts = row_counts(&copy).await?;
        let inspection = inspect(&copy, options.scan_for_secrets, control).await?;
        Ok((schema, counts, inspection))
    }
    .await;
    copy.close().await;
    let (schema, counts, inspection) = described?;
    control.check()?;

    // 3. Write the archive.
    let dest =
        options
            .destination_dir
            .join(archive_file_name(options.kind, created_at, &backup_id));
    let output = {
        let dest = dest.clone();
        let backup_id = backup_id.clone();
        let kind = options.kind;
        let db_copy = snapshot.path().to_path_buf();
        let passphrase = options.passphrase.clone();
        let strict_files = options.strict_files;
        let control = control.clone();
        let secret_refs = inspection.references.clone();
        run_blocking(move || {
            write_archive(
                ArchiveInput {
                    dest: &dest,
                    backup_id: &backup_id,
                    kind,
                    created_at,
                    app_version: APP_VERSION,
                    db_copy: &db_copy,
                    schema,
                    row_counts: counts,
                    secret_refs,
                    roots: &roots,
                    passphrase: passphrase.as_ref(),
                    strict_files,
                },
                &control,
            )
        })
        .await?
    };
    drop(snapshot);

    // From here on a finished archive exists; if anything fails it is removed
    // again so that no unverified file is left looking like a good backup.
    let mut published = RemoveOnDrop::file(dest.clone());
    let manifest = output.manifest;
    let mut descriptor = ArchiveDescriptor {
        format: DESCRIPTOR_FORMAT.to_string(),
        version: DESCRIPTOR_VERSION,
        backup_id: backup_id.clone(),
        kind: options.kind,
        file_name: dest
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default()
            .to_string(),
        size_bytes: output.archive_size,
        archive_sha256: output.archive_sha256.clone(),
        encrypted: manifest.encrypted,
        created_at,
        app_version: APP_VERSION.to_string(),
        schema_version: manifest.latest_schema_version(),
        content_bytes: manifest.total_bytes,
        verified_at: None,
    };

    let mut verified = false;
    if options.verify_after {
        let report = verify_archive(
            &dest,
            options.passphrase.as_ref(),
            ctx.work_dir,
            &Limits::default(),
            control,
        )
        .await?;
        if report.archive_sha256 != output.archive_sha256 || report.manifest != manifest {
            return Err(BackupError::Corrupt(
                "the archive read back differs from what was written".into(),
            ));
        }
        verified = true;
        descriptor.verified_at = Some(aai_core::now());
    }
    write_descriptor(&dest, &descriptor)?;
    published.disarm();

    let mut warnings = Vec::new();
    for finding in &inspection.findings {
        warnings.push(format!(
            "{} row(s) of {}.{} contain text that looks like a credential ({}); it is part of this backup",
            finding.rows, finding.table, finding.column, finding.detector
        ));
    }
    if !manifest.skipped.is_empty() {
        warnings.push(format!(
            "{} file(s) could not be included in the backup",
            manifest.skipped.len()
        ));
    }
    for root in manifest.roots.iter().filter(|r| !r.present) {
        warnings.push(format!(
            "data root {:?} does not exist and was not backed up",
            root.name
        ));
    }
    if let SchemaCompatibility::Incompatible { reason } = compatibility_with_build(&manifest.schema)
    {
        warnings.push(format!(
            "the database schema does not match this build: {reason}"
        ));
    }

    Ok(BackupReport {
        backup_id,
        kind: options.kind,
        path: dest.clone(),
        descriptor_path: descriptor_path(&dest),
        size_bytes: output.archive_size,
        archive_sha256: output.archive_sha256,
        encrypted: manifest.encrypted,
        created_at,
        finished_at: aai_core::now(),
        verified,
        app_version: APP_VERSION.to_string(),
        schema_version: manifest.latest_schema_version(),
        database_bytes: manifest.database.size,
        file_count: manifest.files.len() as u64,
        content_bytes: manifest.total_bytes,
        roots: manifest.roots,
        excluded_count: manifest.excluded.len() as u64,
        skipped: manifest.skipped,
        secret_refs: inspection.references,
        secret_findings: inspection.findings,
        warnings,
    })
}

/// Back up a database **file that no process has open** - the step to run
/// before schema migrations.
///
/// Call it before `aai_storage::Db::open` (which migrates). It returns
/// `Ok(None)` without doing anything when the file does not exist yet or
/// when the database already has every migration of this build, so it is
/// cheap to call on every start. Otherwise it writes a verified,
/// database-only archive of kind [`BackupKind::PreMigration`] into
/// `destination_dir` and returns its report.
///
/// The copy is made by SQLite (`VACUUM INTO`), not by copying files: opening
/// the file first recovers a write-ahead log left behind by an unclean
/// shutdown, exactly as the application's own open would. No migration is
/// run and the journal mode is not changed.
///
/// A database from a *newer* build is reported as [`BackupError::NewerSchema`]
/// (the application must not open it either).
pub async fn pre_migration_backup(
    db_path: &Path,
    destination_dir: &Path,
    control: &Control,
) -> BackupResult<Option<BackupReport>> {
    if !db_path.is_file() {
        return Ok(None);
    }
    let db_dir = db_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .ok_or_else(|| {
            BackupError::Invalid(format!(
                "database path {} has no parent directory",
                db_path.display()
            ))
        })?;
    let work_dir = work_dir_for(db_dir);
    let pool = open_existing(db_path).await?;
    let result = async {
        let applied = applied_migrations(&pool).await?;
        match compatibility_with_build(&applied) {
            SchemaCompatibility::Same => return Ok(None),
            SchemaCompatibility::NewerThanApp { unknown } => {
                return Err(BackupError::NewerSchema { unknown });
            }
            // An incompatible database is still backed up: whatever happens
            // next, the user keeps a copy of it as it was.
            SchemaCompatibility::OlderMigratable { .. }
            | SchemaCompatibility::Incompatible { .. } => {}
        }
        let options = BackupOptions::new(BackupKind::PreMigration, destination_dir);
        let ctx = CreateContext {
            pool: &pool,
            roots: &[],
            work_dir: &work_dir,
            now: aai_core::now(),
        };
        create_backup(ctx, &options, control).await.map(Some)
    }
    .await;
    pool.close().await;
    remove_work_dir_if_empty(&work_dir);
    result
}

/// The private scratch folder next to a database.
pub(crate) fn work_dir_for(db_dir: &Path) -> PathBuf {
    db_dir.join(crate::paths::INTERNAL_DIR_NAMES[1])
}

pub(crate) fn remove_work_dir_if_empty(work_dir: &Path) {
    // `remove_dir` only removes an empty directory; anything else stays.
    match std::fs::remove_dir(work_dir) {
        Ok(()) => {}
        Err(e)
            if matches!(
                e.kind(),
                std::io::ErrorKind::NotFound | std::io::ErrorKind::DirectoryNotEmpty
            ) => {}
        Err(e) => {
            tracing::debug!(path = %work_dir.display(), error = %e, "scratch folder not removed")
        }
    }
}

/// Remove `.partial` files left in `dir` by a backup that was killed (power
/// loss, crash) before it could clean up. Only names this crate produces are
/// touched. Returns the removed paths.
pub fn remove_stale_partials(dir: &Path) -> BackupResult<Vec<PathBuf>> {
    let listing = match std::fs::read_dir(dir) {
        Ok(l) => l,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(BackupError::io_at("list", dir, e)),
    };
    let wanted_suffix = format!(".{ARCHIVE_EXTENSION}{PARTIAL_SUFFIX}");
    let mut removed = Vec::new();
    for entry in listing {
        let path = entry
            .map_err(|e| BackupError::io_at("list", dir, e))?
            .path();
        let is_ours = path.file_name().and_then(|n| n.to_str()).is_some_and(|n| {
            crate::catalog::FILE_PREFIXES
                .iter()
                .any(|p| n.starts_with(p))
                && n.ends_with(&wanted_suffix)
        });
        if is_ours && path.is_file() {
            remove_file_if_exists(&path).map_err(|e| BackupError::io_at("remove", &path, e))?;
            removed.push(path);
        }
    }
    Ok(removed)
}
