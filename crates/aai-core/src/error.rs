use crate::refusal::{Refusal, RefusalCode};
use thiserror::Error;

/// Errors shared across subsystems. Subsystem crates define richer errors and
/// convert into this one at service boundaries (e.g. the desktop command layer).
#[derive(Debug, Error)]
pub enum CoreError {
    #[error("{entity} not found: {id}")]
    NotFound { entity: &'static str, id: String },

    #[error("invalid input: {0}")]
    Invalid(String),

    #[error("conflict: {0}")]
    Conflict(String),

    #[error("permission denied: {0}")]
    PermissionDenied(String),

    #[error("approval required: {0}")]
    ApprovalRequired(String),

    #[error("storage error: {0}")]
    Storage(String),

    #[error("provider error: {0}")]
    Provider(String),

    #[error("internal error: {0}")]
    Internal(String),

    /// A refusal the owner can do something about: it has a stable code.
    /// Its [`Self::code`] and text are those of its general category.
    #[error("{0}")]
    Refused(Box<Refusal>),
}

impl CoreError {
    pub fn not_found(entity: &'static str, id: impl ToString) -> Self {
        Self::NotFound {
            entity,
            id: id.to_string(),
        }
    }

    /// Stable machine-readable code, used by the UI to pick presentation.
    pub fn code(&self) -> &'static str {
        match self {
            Self::NotFound { .. } => "not_found",
            Self::Invalid(_) => "invalid",
            Self::Conflict(_) => "conflict",
            Self::PermissionDenied(_) => "permission_denied",
            Self::ApprovalRequired(_) => "approval_required",
            Self::Storage(_) => "storage",
            Self::Provider(_) => "provider",
            Self::Internal(_) => "internal",
            Self::Refused(r) => r.class_code(),
        }
    }

    /// The refusal's own code and facts, when it has one.
    pub fn refusal(&self) -> Option<&Refusal> {
        match self {
            Self::Refused(r) => Some(r),
            _ => None,
        }
    }

    /// Whether this was refused for `code`.
    pub fn is_refused_for(&self, code: RefusalCode) -> bool {
        self.refusal().is_some_and(|r| r.code == code)
    }

    /// The reason alone, without the category in front of it.
    pub fn reason(&self) -> String {
        match self {
            Self::Refused(r) => r.message.clone(),
            Self::Conflict(m) | Self::PermissionDenied(m) | Self::Invalid(m) => m.clone(),
            other => other.to_string(),
        }
    }
}

pub type CoreResult<T> = Result<T, CoreError>;
