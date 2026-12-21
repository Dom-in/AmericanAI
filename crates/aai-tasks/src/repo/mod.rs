//! SQL repositories. Thin row mapping only: no business rules live here.

mod board_repo;
mod delegation_repo;
mod dependency_repo;
mod history_repo;
mod lease_repo;
mod link_repo;
mod merge_repo;
mod milestone_repo;
mod notice_repo;
mod project_repo;
mod refs;
mod search_repo;
mod task_repo;

pub use board_repo::BoardRepo;
pub use delegation_repo::{DelegationRecord, DelegationRepo};
pub use dependency_repo::DependencyRepo;
pub use history_repo::{HistoryRepo, LoggedEvent};
pub use lease_repo::LeaseRepo;
pub use link_repo::LinkRepo;
pub use merge_repo::{MergeRepo, WaitRow, review_key};
pub use milestone_repo::MilestoneRepo;
pub use notice_repo::NoticeRepo;
pub use project_repo::ProjectRepo;
pub use refs::RefRepo;
pub use search_repo::SearchRepo;
pub use task_repo::{MAX_PAGE, TaskCursor, TaskFilter, TaskRepo};

pub(crate) use task_repo::RANK_STEP;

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
