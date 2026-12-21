//! Errors. Every failure is reported with what it concerned; nothing is
//! swallowed. Detection problems that do not stop detection (an unreadable
//! optional file, a workflow that does not parse) are collected as notes on
//! the result instead, so the owner sees them.

use std::path::PathBuf;

#[derive(Debug, thiserror::Error)]
pub enum ProjectKitError {
    #[error("could not read {path}: {message}")]
    Io { path: PathBuf, message: String },
    #[error("could not parse {file}: {message}")]
    Parse { file: String, message: String },
    #[error("invalid input: {0}")]
    Invalid(String),
    #[error("not found: {0}")]
    NotFound(String),
    #[error("conflict: {0}")]
    Conflict(String),
    #[error("not authorised: {0}")]
    NotAuthorised(String),
    #[error(
        "not enough free disk space on {path}: {free_gb:.1} GB free, at least {need_gb} GB needed before a build. Free some space or move the build folder to another drive in Project setup."
    )]
    LowDisk {
        path: PathBuf,
        free_gb: f64,
        need_gb: u32,
    },
    #[error("storage error: {0}")]
    Storage(#[from] aai_storage::StorageError),
    #[error("git error: {0}")]
    Git(#[from] aai_git::GitError),
}

impl From<sqlx::Error> for ProjectKitError {
    fn from(e: sqlx::Error) -> Self {
        Self::Storage(e.into())
    }
}

impl From<serde_json::Error> for ProjectKitError {
    fn from(e: serde_json::Error) -> Self {
        Self::Storage(e.into())
    }
}

impl From<ProjectKitError> for aai_core::CoreError {
    fn from(e: ProjectKitError) -> Self {
        use aai_core::CoreError;
        match e {
            ProjectKitError::NotFound(id) => CoreError::NotFound {
                entity: "project setup record",
                id,
            },
            ProjectKitError::Invalid(m) => CoreError::Invalid(m),
            ProjectKitError::Conflict(m) => CoreError::Conflict(m),
            ProjectKitError::NotAuthorised(m) => CoreError::PermissionDenied(m),
            ProjectKitError::Storage(e) => CoreError::Storage(e.to_string()),
            ProjectKitError::Git(e @ aai_git::GitError::Updating) => e.into(),
            other => CoreError::Internal(other.to_string()),
        }
    }
}

pub type KitResult<T> = Result<T, ProjectKitError>;
