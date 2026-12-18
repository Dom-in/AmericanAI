//! SQLite repositories for the organisation tables.
//!
//! Repositories are stateless: every function takes the connection to run on,
//! so the same code serves plain reads and multi-statement transactions (the
//! service layer decides where a transaction starts and ends). They map rows to
//! domain types and nothing else; all business rules live in the service layer.

mod company;
mod department;
mod employee;

pub use company::CompanyRepo;
pub use department::DepartmentRepo;
pub use employee::EmployeeRepo;

use aai_storage::StorageError;
use chrono::{DateTime, Utc};
use serde::Serialize;
use serde::de::DeserializeOwned;
use std::str::FromStr;

/// Store a unit enum as its snake_case serde name.
fn enum_str<T: Serialize>(v: &T) -> Result<String, StorageError> {
    match serde_json::to_value(v)? {
        serde_json::Value::String(s) => Ok(s),
        other => Err(StorageError::Corrupt(format!(
            "expected a string-valued enum, got {other}"
        ))),
    }
}

fn enum_parse<T: DeserializeOwned>(s: String) -> Result<T, StorageError> {
    Ok(serde_json::from_value(serde_json::Value::String(s))?)
}

pub(crate) fn parse_id<T: FromStr>(entity: &str, s: &str) -> Result<T, StorageError> {
    s.parse()
        .map_err(|_| StorageError::Corrupt(format!("{entity} id {s:?}")))
}

fn parse_opt_id<T: FromStr>(entity: &str, s: Option<String>) -> Result<Option<T>, StorageError> {
    s.map(|s| parse_id(entity, &s)).transpose()
}

fn parse_opt_ts(s: Option<String>) -> Result<Option<DateTime<Utc>>, StorageError> {
    s.map(|s| aai_storage::parse_ts(&s)).transpose()
}
