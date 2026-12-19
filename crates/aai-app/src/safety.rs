//! Owner pauses connected to the work loop.
//!
//! [`pauses`]: an owner pause (company, department or employee; aai-org)
//! holds work at pick-up and parks running work at its next step. A held task
//! is left exactly as it is, listed by [`crate::AppCore::work_held`] and
//! announced once in Activity.

pub mod pauses;

pub use pauses::{HeldWork, ResumedWork};
