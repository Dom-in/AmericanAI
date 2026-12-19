//! Owner pauses, wake rules and the quiet-run indicator in the work loop.
//!
//! [`pauses`]: an owner pause (company, department or employee; aai-org)
//! holds work at pick-up and parks running work at its next step. A held task
//! is left exactly as it is, listed by [`crate::AppCore::work_held`] and
//! announced once in Activity.
//!
//! [`wakes`]: per-employee wake rules (runs at the same time, an opt-in
//! timer, rest between runs). [`quiet`]: how long running work has gone
//! without progress, for display only.

pub mod pauses;
pub mod quiet;
pub mod wakes;

pub use pauses::{HeldWork, ResumedWork};
pub use quiet::{QuietRun, QuietRuns};
pub use wakes::WakeReport;
