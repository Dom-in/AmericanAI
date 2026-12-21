//! What a run's tool calls are asked under, besides permissions and policy:
//! whether a person can answer its approval requests, and who delegated the
//! work. Read from stored data when the run is prepared, never from model
//! output, and handed to the grant check with every call.

use aai_core::id::EmployeeId;
use aai_runtime::Run;
use aai_tools::Attendance;
use async_trait::async_trait;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RunGrantContext {
    pub attendance: Attendance,
    /// Who delegated the work, nearest first.
    pub delegated_by: Vec<EmployeeId>,
    /// Both were read from the work's records. False when they could not be:
    /// then an empty `delegated_by` does not mean "not delegated".
    pub origin_known: bool,
}

/// Supplies [`RunGrantContext`] for the runs of [`crate::RegistryTools`].
#[async_trait]
pub trait RunContextSource: Send + Sync {
    /// An error is logged by the caller, and the run is then prepared as
    /// unattended with nobody to approve (fail closed: a call that needs a
    /// person is refused rather than run).
    async fn context(&self, run: &Run) -> Result<RunGrantContext, String>;
}
