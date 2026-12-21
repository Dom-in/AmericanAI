//! AmericanAI backup, restore, export/import and data-integrity checking.
//!
//! # What is here
//!
//! - **Backups** ([`BackupService::create_backup`]): a transactionally
//!   consistent copy of the live SQLite database (taken by SQLite itself with
//!   `VACUUM INTO`, never by copying database files) plus selected app-data
//!   folders, streamed into a single archive with a manifest, optionally
//!   encrypted with a passphrase (age format). See [`Manifest`] and the
//!   archive layout in the `archive_write` module source.
//! - **Verification** ([`verify_archive`]): structure, every hash, SQLite's
//!   integrity checks on the contained database, and schema compatibility
//!   with the running build - without changing anything.
//! - **Restore**, in three deliberate steps so that no single call can
//!   replace the user's data:
//!   1. [`RestoreManager::plan_restore`] verifies the archive and describes
//!      exactly what would be replaced; it returns a one-time confirmation
//!      token.
//!   2. [`RestoreManager::stage_restore`] (token required) takes a safety
//!      backup of the current state and stages a verified, already-migrated
//!      replacement beside the live data. Nothing live is touched.
//!   3. [`apply_staged_at_startup`] swaps it in. **The application must call
//!      it at startup before opening the database.** A crash at any point
//!      leaves either the old or the new state, and a failed swap is undone.
//! - **Scheduling and retention** ([`schedule`]): persisted settings and the
//!   pure functions [`schedule::due_now`] and [`schedule::plan_prune`]. No
//!   timers: the application's scheduler calls
//!   [`BackupService::run_scheduled_if_due`].
//! - **Pre-migration backup** ([`pre_migration_backup`]): for a database file
//!   that is not open, before `aai_storage::Db::open` migrates it.
//! - **Export / import** ([`export`]): a company as a versioned JSON bundle,
//!   imported as a new company with fresh ids; task lists and the event log
//!   as CSV or JSON.
//!
//! # Secrets
//!
//! Secret values live in the OS credential store and are never in the
//! database, so they are never in a backup. A manifest lists the secret
//! *references* the database contains ([`SecretReference`]) so the
//! application can tell the user which credentials to enter again after
//! restoring on another machine. This crate has no function that reads or
//! exports secret values.
//!
//! # Startup sequence the application must follow
//!
//! ```ignore
//! // 0. The restore-marker key, from a secret in the app's key provider (OS
//! //    credential store), never from the data folder:
//! let marker_key = aai_backup::MarkerKey::derive(secret.as_bytes())?;
//! // 1. Before the database is opened:
//! match aai_backup::apply_staged_at_startup(&db_path, &marker_key, expected.as_deref()).await {
//!     Ok(_) => {}
//!     Err(BackupError::ApplyFailed { rolled_back: false, .. }) => { /* do not open the database; report and stop */ }
//!     Err(BackupError::StagedRestoreUnusable(_)) => aai_backup::cancel_staged_restore(&db_path, &marker_key)?,
//!     Err(e) => { /* previous state is in place; report `e` and continue */ }
//! }
//! // 2. Still before opening: keep a copy if migrations are about to run.
//! aai_backup::pre_migration_backup(&db_path, &safety_dir, &Control::new()).await?;
//! // 3. Open (and migrate) the database, then:
//! let service = BackupService::new(db, BackupConfig::new(layout, marker_key)?)?;
//! if let Some(applied) = service.acknowledge_restore_result().await? { /* tell the user; prompt for applied.secret_refs */ }
//! ```

mod apply;
mod archive_read;
mod archive_write;
mod backup;
pub mod catalog;
mod control;
mod crypto;
mod dbfile;
mod error;
pub mod export;
mod fsutil;
mod history;
mod layout;
mod manifest;
mod marker_key;
mod paths;
mod planner;
mod restore;
pub mod schedule;
mod schema;
mod secrets;
mod service;
mod verify;

pub use apply::{
    AppliedRestore, ApplyOutcome, PENDING_MARKER_NAME, PendingRestore, PendingState,
    RESULT_FILE_NAME, SetAside, SwapItem, UndoneSwap, UnexpectedSwap, apply_staged_at_startup,
    cancel_staged_restore, holds_replaced_data, pending_marker_path, read_pending,
    read_restore_result, remove_previous_state, result_file_path, undo_unexpected_swap,
    undone_swap_recorded, unexpected_swap,
};
pub use archive_read::Limits;
pub use backup::{
    APP_VERSION, BackupOptions, BackupReport, pre_migration_backup, remove_stale_partials,
};
pub use catalog::{ArchiveDescriptor, CatalogEntry};
pub use control::{CancelFlag, Clock, Control, Phase, Progress, ProgressFn, SystemClock};
pub use crypto::{MIN_PASSPHRASE_CHARS, Passphrase};
pub use dbfile::DatabaseCheck;
pub use error::{BackupError, BackupResult};
pub use history::{BackupEventKind, BackupLogEntry, BackupRecord, BackupStatus};
pub use layout::{DataLayout, DataRoot};
pub use manifest::{
    ARCHIVE_EXTENSION, ARCHIVE_FORMAT, ARCHIVE_FORMAT_VERSION, BackupKind, FileEntry, Manifest,
    MigrationRecord, RootManifest, SkippedEntry,
};
pub use marker_key::{MIN_MARKER_SECRET_BYTES, MarkerKey};
pub use paths::{DB_ENTRY, ExcludeSet, MANIFEST_DIGEST_ENTRY, MANIFEST_ENTRY, ROOTS_PREFIX};
pub use planner::{BackupConfig, RestoreManager, RestorePlan, SAFETY_DIR_NAME, StageOptions};
pub use restore::{
    DatabaseReplacement, RestoreDescription, RootReplacement, StagedRestore, describe_restore,
};
pub use schema::{SchemaCompatibility, build_migrations, compare_schema, compatibility_with_build};
pub use secrets::{
    SecretFinding, SecretInspection, SecretReference, looks_like_secret, secret_references,
};
pub use service::{BackupEvent, BackupService, PruneReport};
pub use verify::{VerifyReport, verify_archive};
