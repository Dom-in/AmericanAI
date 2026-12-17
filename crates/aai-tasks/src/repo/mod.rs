//! SQL repositories. Thin row mapping only: no business rules live here.

mod dependency_repo;
mod project_repo;
mod refs;
mod task_repo;

pub use dependency_repo::DependencyRepo;
pub use project_repo::ProjectRepo;
pub use refs::RefRepo;
pub use task_repo::{TaskFilter, TaskRepo};

use aai_storage::StorageError;
use std::str::FromStr;

/// Parse a typed id column, reporting corruption instead of panicking.
fn parse_id<T: FromStr>(raw: &str, what: &str) -> Result<T, StorageError> {
    raw.parse()
        .map_err(|_| StorageError::Corrupt(format!("{what} id {raw:?}")))
}

fn parse_opt_id<T: FromStr>(raw: Option<String>, what: &str) -> Result<Option<T>, StorageError> {
    raw.map(|s| parse_id(&s, what)).transpose()
}

/// Parse a snake_case enum column.
fn parse_enum<T: FromStr<Err = String>>(raw: &str) -> Result<T, StorageError> {
    raw.parse().map_err(StorageError::Corrupt)
}
