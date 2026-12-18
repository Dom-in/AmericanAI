//! The crate's error type and its mapping onto the shared [`CoreError`].

use crate::paths::PathRejection;
use crate::skill::Diagnostic;
use aai_core::CoreError;
use aai_storage::StorageError;
use thiserror::Error;

/// Everything that can go wrong in the skills layer.
///
/// Variants are deliberately specific: the review UI needs to tell "this
/// package is malformed" apart from "this package was tampered with" and from
/// "you asked for something the package never requested".
#[derive(Debug, Error)]
pub enum SkillError {
    #[error("{entity} not found: {id}")]
    NotFound { entity: &'static str, id: String },

    /// A `SKILL.md` failed validation. Every problem found is listed.
    #[error("invalid skill at {path}: {}", join_diagnostics(.diagnostics))]
    InvalidSkill {
        path: String,
        diagnostics: Vec<Diagnostic>,
    },

    #[error("invalid package manifest: {0}")]
    InvalidManifest(String),

    /// A relative path was refused before touching the filesystem, or resolved
    /// somewhere it must not.
    #[error("path {path:?} rejected: {reason}")]
    InvalidPath { path: String, reason: PathRejection },

    #[error("{what} exceeds the limit of {limit} bytes")]
    TooLarge { what: String, limit: u64 },

    /// The archive could not be read (corrupt, encrypted, unsupported compression).
    #[error("archive error: {0}")]
    Archive(String),

    /// The archive or folder broke a size, count or compression-ratio limit; nothing was staged.
    #[error("package exceeds safety limits: {0}")]
    LimitExceeded(String),

    #[error("conflict: {0}")]
    Conflict(String),

    /// An approval tried to grant something the package did not request.
    #[error("cannot grant a permission the package did not request: {0}")]
    PermissionNotRequested(String),

    /// A learned skill asked for more than the task it was learned from was permitted.
    #[error("exceeds the permissions of the work it was learned from: {0}")]
    ExceedsSource(String),

    /// The actor may not do this (an AI employee approving, a device proposing, a role too low).
    #[error("not permitted: {0}")]
    NotPermitted(String),

    /// Approval was attempted without acknowledging serious scan findings.
    #[error("review required: {0}")]
    ReviewRequired(String),

    /// The skill exists on disk but agents may not see it (pending, rejected, disabled, not assigned).
    #[error("skill not available: {0}")]
    NotAvailable(String),

    /// Installed files no longer match what the user approved.
    #[error("package {package} {version} is quarantined: {reason}")]
    Quarantined {
        package: String,
        version: String,
        reason: String,
    },

    #[error("fetch failed: {0}")]
    Fetch(String),

    #[error("not supported: {0}")]
    Unsupported(String),

    #[error("invalid input: {0}")]
    Invalid(String),

    #[error("{context}: {source}")]
    Io {
        context: String,
        #[source]
        source: std::io::Error,
    },

    #[error(transparent)]
    Storage(#[from] StorageError),
}

fn join_diagnostics(d: &[Diagnostic]) -> String {
    d.iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join("; ")
}

impl SkillError {
    pub(crate) fn io(context: impl Into<String>, source: std::io::Error) -> Self {
        Self::Io {
            context: context.into(),
            source,
        }
    }

    pub(crate) fn not_found(entity: &'static str, id: impl ToString) -> Self {
        Self::NotFound {
            entity,
            id: id.to_string(),
        }
    }

    pub(crate) fn path(path: impl Into<String>, reason: PathRejection) -> Self {
        Self::InvalidPath {
            path: path.into(),
            reason,
        }
    }
}

impl From<sqlx::Error> for SkillError {
    fn from(e: sqlx::Error) -> Self {
        Self::Storage(StorageError::Sqlx(e))
    }
}

impl From<serde_json::Error> for SkillError {
    fn from(e: serde_json::Error) -> Self {
        Self::Storage(StorageError::Json(e))
    }
}

impl From<SkillError> for CoreError {
    fn from(e: SkillError) -> Self {
        match e {
            SkillError::NotFound { entity, id } => CoreError::NotFound { entity, id },
            SkillError::InvalidSkill { .. }
            | SkillError::InvalidManifest(_)
            | SkillError::InvalidPath { .. }
            | SkillError::TooLarge { .. }
            | SkillError::Archive(_)
            | SkillError::LimitExceeded(_)
            | SkillError::Unsupported(_) => CoreError::Invalid(e.to_string()),
            // These share the core variant's prefix ("invalid input", "conflict"):
            // pass the bare message so it is not shown twice.
            SkillError::Invalid(message) => CoreError::Invalid(message),
            SkillError::Conflict(message) => CoreError::Conflict(message),
            SkillError::PermissionNotRequested(_)
            | SkillError::ExceedsSource(_)
            | SkillError::NotPermitted(_)
            | SkillError::NotAvailable(_)
            | SkillError::Quarantined { .. } => CoreError::PermissionDenied(e.to_string()),
            SkillError::ReviewRequired(_) => CoreError::ApprovalRequired(e.to_string()),
            SkillError::Fetch(_) => CoreError::Provider(e.to_string()),
            SkillError::Io { .. } => CoreError::Internal(e.to_string()),
            SkillError::Storage(s) => s.into(),
        }
    }
}

pub type SkillResult<T> = Result<T, SkillError>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn core_errors_do_not_repeat_the_prefix() {
        let conflict = CoreError::from(SkillError::Conflict("already installed".into()));
        assert_eq!(conflict.to_string(), "conflict: already installed");
        let invalid = CoreError::from(SkillError::Invalid("bad version".into()));
        assert_eq!(invalid.to_string(), "invalid input: bad version");
    }
}
