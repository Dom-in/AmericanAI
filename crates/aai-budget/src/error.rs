//! Errors of the budget subsystem.

use aai_core::CoreError;
use aai_storage::StorageError;

#[derive(Debug, thiserror::Error)]
pub enum BudgetError {
    #[error("database error: {0}")]
    Sqlx(#[from] sqlx::Error),

    #[error("{0}")]
    Storage(#[from] StorageError),

    #[error("{entity} not found: {id}")]
    NotFound { entity: &'static str, id: String },

    #[error("invalid input: {0}")]
    Invalid(String),

    /// A cap below what the scope has already spent this period.
    #[error(
        "the cap of {requested} is below what is already spent this period ({spent}); \
         choose at least {spent}"
    )]
    CapBelowSpend { requested: String, spent: String },

    /// A raise that would leave the scope still over its cap.
    #[error(
        "raising the cap to {requested} would not resume work: {used} is already spent or \
         held for runs in progress; choose more than {used}"
    )]
    RaiseDoesNotResume { requested: String, used: String },

    /// Recorded costs are in US dollars; there are no exchange rates.
    #[error(
        "money caps must be in {recorded}, the currency costs are recorded in; \
         {requested} would need an exchange rate, which is not kept"
    )]
    UnsupportedCurrency {
        requested: String,
        recorded: &'static str,
    },

    #[error("conflict: {0}")]
    Conflict(String),

    /// The actor may not make this budget change.
    #[error("permission denied: {0}")]
    PermissionDenied(String),

    /// Stored data that does not parse. Reported, never defaulted.
    #[error("corrupt budget record: {0}")]
    Corrupt(String),
}

pub type BudgetResult<T> = Result<T, BudgetError>;

impl BudgetError {
    pub(crate) fn not_found(entity: &'static str, id: impl ToString) -> Self {
        Self::NotFound {
            entity,
            id: id.to_string(),
        }
    }
}

impl From<BudgetError> for CoreError {
    fn from(e: BudgetError) -> Self {
        match e {
            BudgetError::NotFound { entity, id } => CoreError::NotFound { entity, id },
            BudgetError::Invalid(_)
            | BudgetError::CapBelowSpend { .. }
            | BudgetError::RaiseDoesNotResume { .. }
            | BudgetError::UnsupportedCurrency { .. } => CoreError::Invalid(e.to_string()),
            BudgetError::Conflict(m) => CoreError::Conflict(m),
            BudgetError::PermissionDenied(m) => CoreError::PermissionDenied(m),
            BudgetError::Sqlx(_) | BudgetError::Storage(_) => CoreError::Storage(e.to_string()),
            BudgetError::Corrupt(_) => CoreError::Internal(e.to_string()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn user_errors_map_to_invalid() {
        let e = BudgetError::CapBelowSpend {
            requested: "1.00 USD".into(),
            spent: "2.00 USD".into(),
        };
        let msg = e.to_string();
        assert!(msg.contains("below what is already spent"), "{msg}");
        assert_eq!(CoreError::from(e).code(), "invalid");
        assert_eq!(
            CoreError::from(BudgetError::not_found("budget incident", "x")).code(),
            "not_found"
        );
        assert_eq!(
            CoreError::from(BudgetError::Conflict("c".into())).code(),
            "conflict"
        );
    }
}
