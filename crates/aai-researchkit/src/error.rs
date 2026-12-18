//! Research notebook errors.

use aai_storage::StorageError;
use aai_tools::ToolError;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum ResearchError {
    /// The request is malformed or breaks a notebook rule.
    #[error("{0}")]
    Invalid(String),

    #[error("{entity} {id} not found in this task's research notebook")]
    NotFound { entity: &'static str, id: String },

    /// A per-notebook cap was reached.
    #[error("{0}")]
    Limit(String),

    #[error(transparent)]
    Storage(#[from] StorageError),
}

impl ResearchError {
    pub fn invalid(msg: impl Into<String>) -> Self {
        Self::Invalid(msg.into())
    }

    pub fn not_found(entity: &'static str, id: impl Into<String>) -> Self {
        Self::NotFound {
            entity,
            id: id.into(),
        }
    }
}

impl From<sqlx::Error> for ResearchError {
    fn from(e: sqlx::Error) -> Self {
        Self::Storage(StorageError::Sqlx(e))
    }
}

impl From<ResearchError> for ToolError {
    fn from(e: ResearchError) -> Self {
        match e {
            ResearchError::Invalid(m) => ToolError::InvalidArguments(m),
            ResearchError::NotFound { entity, id } => ToolError::NotFound { entity, id },
            ResearchError::Limit(m) => ToolError::Execution(m),
            ResearchError::Storage(s) => ToolError::Storage(s),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_to_tool_error_codes() {
        let cases = [
            (ResearchError::invalid("x"), "invalid_arguments"),
            (ResearchError::not_found("claim", "C9"), "not_found"),
            (ResearchError::Limit("full".into()), "execution"),
            (
                ResearchError::Storage(StorageError::Corrupt("x".into())),
                "storage",
            ),
        ];
        for (e, code) in cases {
            assert_eq!(ToolError::from(e).code(), code);
        }
    }
}
