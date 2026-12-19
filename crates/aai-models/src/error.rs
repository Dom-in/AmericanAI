use aai_storage::StorageError;

#[derive(Debug, thiserror::Error)]
pub enum CatalogError {
    #[error(transparent)]
    Storage(#[from] StorageError),
    #[error("invalid input: {0}")]
    Invalid(String),
    #[error("model {model_id} is not in the catalogue for this scope")]
    NotFound { model_id: String },
    #[error(
        "model {model_id} came from the provider's listing; only manual entries can be {action}"
    )]
    NotManual {
        model_id: String,
        action: &'static str,
    },
    #[error("model {model_id} is already in the catalogue for this scope")]
    Duplicate { model_id: String },
}

impl From<sqlx::Error> for CatalogError {
    fn from(e: sqlx::Error) -> Self {
        Self::Storage(StorageError::Sqlx(e))
    }
}

impl From<serde_json::Error> for CatalogError {
    fn from(e: serde_json::Error) -> Self {
        Self::Storage(StorageError::Json(e))
    }
}

pub type Result<T> = std::result::Result<T, CatalogError>;
