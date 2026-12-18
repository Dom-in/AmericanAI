//! AmericanAI run reports.
//!
//! A [`RunReport`] says what a finished or stopped run actually did, built
//! only from what was recorded: the run row and its state, tool execution
//! records, approval requests, handover reports, the usage log and the tail
//! of the transcript. No model is involved and nothing is inferred beyond
//! what a record shows. Where the record is silent the report says so.
//!
//! The employee's own final message is kept apart and labelled as a claim;
//! [`RunReport::claims_vs_evidence`] sets claims such as "tests pass" or
//! "done" against the recorded checks.
//!
//! ```ignore
//! let report = aai_runreport::build(&db, run_id).await?;
//! let markdown = report.to_markdown();
//! ```

mod analyze;
mod claims;
mod evidence;
mod load;
mod model;
mod parse;
mod render;
mod report;

pub use load::{MAX_APPROVALS, MAX_EXECUTIONS, MAX_HANDOVERS, MAX_MODELS, MAX_TAIL_MESSAGES};
pub use model::*;

use aai_core::id::RunId;
use aai_runtime::RuntimeError;
use aai_storage::{Db, StorageError};

#[derive(Debug, thiserror::Error)]
pub enum ReportError {
    #[error("run not found: {0}")]
    RunNotFound(RunId),
    #[error(transparent)]
    Runtime(RuntimeError),
    #[error(transparent)]
    Storage(#[from] StorageError),
}

impl From<ReportError> for aai_core::CoreError {
    fn from(e: ReportError) -> Self {
        match e {
            ReportError::RunNotFound(id) => aai_core::CoreError::not_found("run", id),
            ReportError::Runtime(r) => r.into(),
            ReportError::Storage(s) => s.into(),
        }
    }
}

/// Build the report for `run_id` from the database. Read-only.
pub async fn build(db: &Db, run_id: RunId) -> Result<RunReport, ReportError> {
    let recorded = load::load(db, run_id).await?;
    Ok(report::assemble(recorded))
}
