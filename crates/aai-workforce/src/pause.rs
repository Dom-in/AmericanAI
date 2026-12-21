//! Owner pauses (company, department or employee) as the worker sees them.
//!
//! `aai-org` owns the pauses and the rules; this module applies them to the
//! work loop (see `crates/aai-org/PAUSE_WIRING.md`):
//!
//! * At pick-up, [`Worker::pass`](crate::Worker::pass) asks a [`PauseCheck`]
//!   about the assignee of every task it would start or resume. A held task is
//!   left exactly as it is and listed in
//!   [`PassReport::paused`](crate::PassReport::paused). An error from the check
//!   holds the task too (fail closed), and is logged.
//! * Between steps, the engine's [`RunControl`] consults a [`PauseBoard`]: the
//!   worker's latest answer per employee, refreshed on every pass for the work
//!   it is running. A run of a paused employee is parked (`AgentStatus::Paused`,
//!   checkpoint kept) with a reason starting with [`ORG_PAUSE_PREFIX`]; once the
//!   pause is lifted the worker resumes it like any other unfinished run.
//!
//! A pause never cancels, fails or reassigns anything.

use aai_core::CoreResult;
use aai_core::id::EmployeeId;
use aai_org::{OrgService, PauseReason, PauseScope};
use aai_runtime::{Run, RunControl};
use async_trait::async_trait;
use std::collections::HashMap;
use std::sync::{Arc, RwLock};

/// Start of the reason recorded on a run parked by an owner pause. The worker
/// resumes such runs (and only such paused runs) once the pause is lifted.
pub const ORG_PAUSE_PREFIX: &str = "Held by an owner pause: ";

/// Answers whether an employee's work is held by an owner pause.
#[async_trait]
pub trait PauseCheck: Send + Sync {
    /// `Some` if any pause covering the employee is active. An error means the
    /// answer is unknown; the worker then does not start the work.
    async fn is_paused(&self, employee: EmployeeId) -> CoreResult<Option<PauseReason>>;
}

#[async_trait]
impl PauseCheck for OrgService {
    async fn is_paused(&self, employee: EmployeeId) -> CoreResult<Option<PauseReason>> {
        Ok(OrgService::is_paused(self, employee).await?)
    }
}

/// Why the worker held a task this pass.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PauseHold {
    /// An owner pause covers the assignee.
    Paused(PauseReason),
    /// The pause check failed; the task was held to be safe.
    CheckFailed(String),
}

impl PauseHold {
    /// One line for the activity view and run reasons.
    pub fn describe(&self) -> String {
        match self {
            Self::Paused(why) => describe(why),
            Self::CheckFailed(e) => format!("the pause check failed ({e}); not starting work"),
        }
    }
}

/// "department paused by the owner: <reason>".
pub fn describe(why: &PauseReason) -> String {
    let scope = match why.scope {
        PauseScope::Company(_) => "company",
        PauseScope::Department(_) => "department",
        PauseScope::Employee(_) => "employee",
    };
    format!("{scope} paused by the owner: {}", why.reason)
}

/// The worker's latest pause answers, read by the engine between steps.
///
/// Holds only what the worker has learnt; an employee it has not checked is
/// not held here (the pick-up check still applies before any start).
#[derive(Clone, Default)]
pub struct PauseBoard {
    held: Arc<RwLock<HashMap<EmployeeId, String>>>,
}

impl PauseBoard {
    pub fn new() -> Self {
        Self::default()
    }

    /// Record the outcome of a check for `employee`.
    pub fn record(&self, employee: EmployeeId, hold: Option<&PauseHold>) {
        let mut held = self.held.write().unwrap_or_else(|p| p.into_inner());
        match hold {
            Some(h) => {
                held.insert(employee, h.describe());
            }
            None => {
                held.remove(&employee);
            }
        }
    }

    /// Why `employee` is held, if the last check said so.
    pub fn held(&self, employee: EmployeeId) -> Option<String> {
        match self.held.read() {
            Ok(held) => held.get(&employee).cloned(),
            // Fail closed: an unreadable board holds everyone.
            Err(_) => Some("pause state unavailable".into()),
        }
    }

    /// A run control that applies `inner` first (emergency stop, the owner's
    /// Stop on a run...) and then this board. Pass the result to the engine.
    pub fn control_after(&self, inner: Arc<dyn RunControl>) -> Arc<dyn RunControl> {
        Arc::new(Combined {
            inner,
            board: self.clone(),
        })
    }
}

impl RunControl for PauseBoard {
    fn should_pause(&self, run: &Run) -> Option<String> {
        self.held(run.employee_id)
            .map(|why| format!("{ORG_PAUSE_PREFIX}{why}"))
    }
}

struct Combined {
    inner: Arc<dyn RunControl>,
    board: PauseBoard,
}

impl RunControl for Combined {
    fn should_pause(&self, run: &Run) -> Option<String> {
        self.inner
            .should_pause(run)
            .or_else(|| self.board.should_pause(run))
    }

    fn cut_off(&self, run: &Run) -> Option<aai_tools::CancellationToken> {
        self.inner.cut_off(run)
    }
}

/// The run was parked by an owner pause (not by a person's Stop or the
/// emergency stop), so the worker may resume it once the pause is lifted.
pub fn parked_by_pause(run: &Run) -> bool {
    run.status == aai_runtime::AgentStatus::Paused
        && run
            .state
            .status_reason
            .as_deref()
            .is_some_and(|r| r.starts_with(ORG_PAUSE_PREFIX))
}

/// Ask `check` about `employee`, failing closed, and record the answer on `board`.
pub async fn check_and_record(
    check: &dyn PauseCheck,
    board: &PauseBoard,
    employee: EmployeeId,
) -> Option<PauseHold> {
    let hold = match check.is_paused(employee).await {
        Ok(None) => None,
        Ok(Some(why)) => Some(PauseHold::Paused(why)),
        Err(e) => {
            tracing::error!(%employee, error = %e, "pause check failed; not starting work");
            Some(PauseHold::CheckFailed(e.to_string()))
        }
    };
    board.record(employee, hold.as_ref());
    hold
}
