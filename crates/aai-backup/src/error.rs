//! The crate's error type.
//!
//! Variants are deliberately specific: the UI has to tell a user the
//! difference between "wrong passphrase", "this file was damaged" and "this
//! backup is from a newer version of the app", and callers must be able to
//! match on them without parsing messages.

use aai_core::CoreError;
use std::path::{Path, PathBuf};

pub type BackupResult<T> = Result<T, BackupError>;

#[derive(Debug, thiserror::Error)]
pub enum BackupError {
    #[error("{context}: {source}")]
    Io {
        context: String,
        #[source]
        source: std::io::Error,
    },

    #[error("database error: {0}")]
    Database(#[from] sqlx::Error),

    #[error("storage error: {0}")]
    Storage(#[from] aai_storage::StorageError),

    #[error("serialization error: {0}")]
    Json(#[from] serde_json::Error),

    #[error("invalid request: {0}")]
    Invalid(String),

    #[error("operation cancelled")]
    Cancelled,

    /// The live database failed SQLite's own integrity checks. No archive is
    /// produced, so retention can never rotate good backups out in favour of
    /// a copy of a damaged database.
    #[error("the source database failed its integrity check: {0}")]
    SourceDatabaseCorrupt(String),

    /// A file inside a data root shrank while it was being read.
    #[error("{path} changed while it was being backed up")]
    SourceChanged { path: PathBuf },

    /// The file is not a backup archive of this application at all.
    #[error("not an AmericanAI backup archive: {0}")]
    NotAnArchive(String),

    /// The archive ends before its end marker.
    #[error("the archive is truncated: {0}")]
    Truncated(String),

    /// The archive's bytes are damaged (bad compression stream, bad checksum, bad tar structure).
    #[error("the archive is corrupt: {0}")]
    Corrupt(String),

    #[error("checksum mismatch for {entry}: expected {expected}, found {actual}")]
    HashMismatch {
        entry: String,
        expected: String,
        actual: String,
    },

    #[error("the archive is missing {0}")]
    MissingEntry(String),

    #[error("the archive contains an entry its manifest does not list: {0}")]
    UnexpectedEntry(String),

    #[error("invalid manifest: {0}")]
    BadManifest(String),

    #[error("unsupported archive format version {found} (this build reads up to {supported})")]
    UnsupportedFormat { found: u32, supported: u32 },

    /// Path traversal, absolute path, link, device name or other entry that
    /// must never be written to disk.
    #[error("unsafe archive entry {entry:?}: {reason}")]
    UnsafeEntry { entry: String, reason: String },

    #[error("archive exceeds a safety limit: {0}")]
    LimitExceeded(String),

    #[error("the archive is encrypted; a passphrase is required")]
    PassphraseRequired,

    /// The passphrase does not open the archive. (Damage confined to the
    /// passphrase-wrapped key in the header is cryptographically
    /// indistinguishable from a wrong passphrase and reports this too.)
    #[error("wrong passphrase")]
    WrongPassphrase,

    /// The encrypted archive failed authentication: it was modified, damaged or cut short.
    #[error("the encrypted archive failed authentication (modified, damaged or truncated): {0}")]
    Tampered(String),

    #[error("encryption error: {0}")]
    Encryption(String),

    /// The archive was written by a newer version of the application.
    #[error(
        "the backup was made by a newer version of AmericanAI (unknown schema migrations: {unknown:?}); update the app to restore it"
    )]
    NewerSchema { unknown: Vec<i64> },

    #[error("the backup's database schema is incompatible with this build: {0}")]
    IncompatibleSchema(String),

    /// The database inside an archive (or a staged restore) failed its checks.
    #[error("database check failed: {0}")]
    DatabaseCheckFailed(String),

    #[error("migrating the restored database failed: {0}")]
    MigrationFailed(String),

    /// The confirmation token is unknown, expired, already used, or the archive changed since the plan.
    #[error("restore confirmation rejected: {0}")]
    ConfirmationRejected(String),

    #[error("a staged restore is already pending ({marker}); apply or cancel it first")]
    RestoreAlreadyPending { marker: PathBuf },

    #[error("no staged restore is pending")]
    NoPendingRestore,

    /// The pending-restore marker or the staged data cannot be trusted. The
    /// live data has NOT been modified.
    #[error("the staged restore is unusable: {0}")]
    StagedRestoreUnusable(String),

    /// A marker whose swap has begun is not for the restore staged last (an
    /// old one put back, or the credential store lost its record). Nothing is
    /// done with it; the database must not be opened until someone looks.
    #[error("the restore marker is not for the restore staged last: {0}")]
    RestoreNotExpected(String),

    /// Applying the staged restore failed. `rolled_back` says whether the
    /// previous state was put back completely.
    #[error(
        "applying the restore failed at {step}: {cause} (previous state restored: {rolled_back})"
    )]
    ApplyFailed {
        step: String,
        cause: String,
        rolled_back: bool,
    },

    /// A company export bundle failed validation; nothing was imported.
    #[error("the import bundle is invalid: {}", .0.join("; "))]
    ImportInvalid(Vec<String>),

    #[error("{entity} not found: {id}")]
    NotFound { entity: &'static str, id: String },

    #[error("internal error: {0}")]
    Internal(String),
}

impl BackupError {
    pub(crate) fn io(context: impl Into<String>, source: std::io::Error) -> Self {
        Self::Io {
            context: context.into(),
            source,
        }
    }

    pub(crate) fn io_at(action: &str, path: &Path, source: std::io::Error) -> Self {
        Self::Io {
            context: format!("{action} {}", path.display()),
            source,
        }
    }

    /// Stable machine-readable code for the UI.
    pub fn code(&self) -> &'static str {
        match self {
            Self::Io { .. } => "io",
            Self::Database(_) | Self::Storage(_) => "storage",
            Self::Json(_) => "serialization",
            Self::Invalid(_) => "invalid",
            Self::Cancelled => "cancelled",
            Self::SourceDatabaseCorrupt(_) => "source_database_corrupt",
            Self::SourceChanged { .. } => "source_changed",
            Self::NotAnArchive(_) => "not_an_archive",
            Self::Truncated(_) => "archive_truncated",
            Self::Corrupt(_) => "archive_corrupt",
            Self::HashMismatch { .. } => "hash_mismatch",
            Self::MissingEntry(_) => "missing_entry",
            Self::UnexpectedEntry(_) => "unexpected_entry",
            Self::BadManifest(_) => "bad_manifest",
            Self::UnsupportedFormat { .. } => "unsupported_format",
            Self::UnsafeEntry { .. } => "unsafe_entry",
            Self::LimitExceeded(_) => "limit_exceeded",
            Self::PassphraseRequired => "passphrase_required",
            Self::WrongPassphrase => "wrong_passphrase",
            Self::Tampered(_) => "tampered",
            Self::Encryption(_) => "encryption",
            Self::NewerSchema { .. } => "newer_schema",
            Self::IncompatibleSchema(_) => "incompatible_schema",
            Self::DatabaseCheckFailed(_) => "database_check_failed",
            Self::MigrationFailed(_) => "migration_failed",
            Self::ConfirmationRejected(_) => "confirmation_rejected",
            Self::RestoreAlreadyPending { .. } => "restore_already_pending",
            Self::NoPendingRestore => "no_pending_restore",
            Self::StagedRestoreUnusable(_) => "staged_restore_unusable",
            Self::RestoreNotExpected(_) => "restore_not_expected",
            Self::ApplyFailed { .. } => "apply_failed",
            Self::ImportInvalid(_) => "import_invalid",
            Self::NotFound { .. } => "not_found",
            Self::Internal(_) => "internal",
        }
    }
}

impl From<BackupError> for CoreError {
    fn from(e: BackupError) -> Self {
        match e {
            BackupError::Invalid(m) => CoreError::Invalid(m),
            BackupError::NotFound { entity, id } => CoreError::NotFound { entity, id },
            e @ (BackupError::PassphraseRequired
            | BackupError::WrongPassphrase
            | BackupError::ConfirmationRejected(_)
            | BackupError::ImportInvalid(_)
            | BackupError::NotAnArchive(_)
            | BackupError::BadManifest(_)
            | BackupError::UnsupportedFormat { .. }
            | BackupError::UnsafeEntry { .. }
            | BackupError::NewerSchema { .. }
            | BackupError::IncompatibleSchema(_)) => CoreError::Invalid(e.to_string()),
            e @ (BackupError::RestoreAlreadyPending { .. }
            | BackupError::NoPendingRestore
            | BackupError::Cancelled) => CoreError::Conflict(e.to_string()),
            e @ (BackupError::Internal(_) | BackupError::Encryption(_)) => {
                CoreError::Internal(e.to_string())
            }
            other => CoreError::Storage(other.to_string()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_to_core_error_by_category() {
        assert_eq!(
            CoreError::from(BackupError::WrongPassphrase).code(),
            "invalid"
        );
        assert_eq!(CoreError::from(BackupError::Cancelled).code(), "conflict");
        assert_eq!(
            CoreError::from(BackupError::Corrupt("x".into())).code(),
            "storage"
        );
        assert_eq!(
            CoreError::from(BackupError::NotFound {
                entity: "company",
                id: "1".into()
            })
            .code(),
            "not_found"
        );
    }

    #[test]
    fn wrong_passphrase_and_tampering_have_distinct_codes() {
        assert_ne!(
            BackupError::WrongPassphrase.code(),
            BackupError::Tampered(String::new()).code()
        );
    }
}
