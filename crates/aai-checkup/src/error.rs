//! Why a check could not run. Turned into a "could not check" finding by the
//! runner; never swallowed.

use aai_storage::StorageError;

#[derive(Debug, thiserror::Error)]
pub enum CheckError {
    #[error("the database could not be read ({0})")]
    Database(#[from] sqlx::Error),
    #[error("a stored record could not be understood ({0})")]
    Corrupt(String),
}

impl From<StorageError> for CheckError {
    fn from(e: StorageError) -> Self {
        match e {
            StorageError::Sqlx(e) => Self::Database(e),
            other => Self::Corrupt(other.to_string()),
        }
    }
}

pub type CheckResult<T> = Result<T, CheckError>;

/// Parse a JSON column, naming the record when it cannot be read.
pub(crate) fn parse_json<T: serde::de::DeserializeOwned>(
    what: &str,
    id: &str,
    raw: &str,
) -> CheckResult<T> {
    serde_json::from_str(raw).map_err(|e| CheckError::Corrupt(format!("{what} {id}: {e}")))
}

/// Parse a timestamp column, naming the record when it cannot be read.
pub(crate) fn parse_time(
    what: &str,
    id: &str,
    raw: &str,
) -> CheckResult<chrono::DateTime<chrono::Utc>> {
    aai_storage::parse_ts(raw).map_err(|e| CheckError::Corrupt(format!("{what} {id}: {e}")))
}
