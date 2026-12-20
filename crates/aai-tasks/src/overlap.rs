//! Overlap detection for tasks run in parallel on the same repository (FG-10).
//!
//! * [`predict`] – which files and modules a task is expected to touch,
//!   from its text. Pure; the application refines it with the code index.
//! * [`decide`] – whether a task may start next to the work under way, per
//!   the company's [`aai_core::OverlapMode`]. Pure.
//! * [`leases`] – expiring leases on files and modules while runs are going,
//!   so a second writer is warned or held instead of clobbering the first.
//! * [`notices`] – what the board shows about overlapping work, kept across
//!   restarts.
//!
//! This is coordination, not a security boundary: it decides when work
//! runs and what a run is told, never what a run is permitted to do.

pub mod decide;
pub mod leases;
pub mod notices;
pub mod predict;

#[cfg(test)]
mod tests;

pub use decide::{Admission, Overlap, admit, overlap_between, plan_parallel};
pub use leases::{DEFAULT_LEASE_TTL_SECS, Lease, LeaseKind, LeaseScope, WorkLeases};
pub use notices::{OverlapKind, OverlapNotice, OverlapNotices};
pub use predict::{Footprint, path_mentions, predict_from_text, symbol_mentions, task_text};
