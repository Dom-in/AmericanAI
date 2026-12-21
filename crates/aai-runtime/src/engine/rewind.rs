//! Rewinding a run to step N so it continues from there (FG-04).
//!
//! The engine cuts the transcript (see `store::rewinds`); files are the
//! application's business (aai-undo). A rewind needs the run to be still:
//! not executing, not mid-step, and not holding a call for a decision (an
//! approval granted later would run a call the rewind cut off).

use super::*;
use crate::store::{Rewind, RewindPlan};

/// Status a rewound run is left in, until it is started again.
pub const REWOUND_STATUS: AgentStatus = AgentStatus::Paused;

/// Where to rewind a run to, and who asked.
#[derive(Debug, Clone)]
pub struct RewindTo {
    /// The run continues after this step (0: from the start).
    pub to_step: u32,
    /// A new instruction for the continued run, if any.
    pub instruction: Option<String>,
    /// The person who asked, as recorded with the rewind (the caller has
    /// verified they may; the runtime has no notion of people).
    pub requested_by: String,
}

impl Engine {
    /// What rewinding `id` to `to_step` would cut off. Changes nothing.
    pub async fn rewind_plan(&self, id: RunId, to_step: u32) -> Result<RewindPlan, RuntimeError> {
        let run = self.store.get(id).await?;
        if self.is_executing(id) {
            return Err(working());
        }
        check_rewindable(&run)?;
        self.store.plan_rewind(id, to_step).await
    }

    /// Cut the run back to the end of step `to_step` and leave it paused,
    /// ready to continue from there. The cut-off part is archived, not
    /// deleted. The model is told on its next turn that the run was rewound
    /// and that side effects outside the workspace were not undone, followed
    /// by the instruction when one is given.
    pub async fn rewind(&self, id: RunId, to: RewindTo) -> Result<Rewind, RuntimeError> {
        let RewindTo {
            to_step,
            instruction,
            requested_by,
        } = to;
        // Hold the execution guard so the run cannot start while it is cut.
        let _guard = {
            let mut set = self
                .executing
                .lock()
                .map_err(|_| RuntimeError::Corrupt("execution guard poisoned".into()))?;
            if !set.insert(id) {
                return Err(working());
            }
            Guard {
                set: self.executing.clone(),
                id,
            }
        };
        let mut run = self.store.get(id).await?;
        check_rewindable(&run)?;
        let instruction = instruction
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let before = (run.status, run.state.clone());

        run.status = REWOUND_STATUS;
        run.finished_at = None;
        run.state.steps = to_step;
        run.state.result = None;
        run.state.awaiting_approval = None;
        run.state.pending_handover = false;
        run.state.retry_at = None;
        run.state.loop_guard = LoopGuardState::default();
        // Its position is in the transcript that is being cut.
        run.state.compaction = None;
        run.state.cut_offs.retain(|c| c.step <= to_step);
        run.state.status_reason = Some(format!("rewound to step {to_step} by the owner"));
        run.state.stop_cause = Some(StopCause::Rewound);
        run.state.last_completed_action = Some(format!("Rewound to step {to_step}"));

        let notice = Message::user(rewind_notice(to_step, instruction.as_deref()));
        let rewind = self
            .store
            .apply_rewind(
                &mut run,
                before,
                to_step,
                instruction,
                &requested_by,
                &notice,
            )
            .await?;
        self.publish(
            EventKind::AgentPaused,
            format!(
                "{} was rewound to step {to_step} of {}",
                run.state.identity.name, rewind.from_step
            ),
            &run,
            json!({
                "rewind_id": rewind.id,
                "to_step": to_step,
                "from_step": rewind.from_step,
            }),
        );
        Ok(rewind)
    }
}

fn working() -> RuntimeError {
    RuntimeError::CannotRewind("the run is working right now; stop it first".into())
}

/// The run is still: not mid-step and not holding a call for a decision.
/// (Whether an activation is executing is checked by the caller.)
fn check_rewindable(run: &Run) -> Result<(), RuntimeError> {
    if run.status.is_active() {
        return Err(working());
    }
    if run.status == AgentStatus::WaitingForApproval {
        return Err(RuntimeError::CannotRewind(
            "the run is holding an action for a decision; approve or reject it first".into(),
        ));
    }
    Ok(())
}

/// What the model reads first after a rewind.
pub fn rewind_notice(to_step: u32, instruction: Option<&str>) -> String {
    let mut text = format!(
        "The owner rewound this run to the end of step {to_step}. Everything you did after that \
         step was taken out of this conversation. Files in the workspace that were written with \
         the file tools were put back as they were after step {to_step} where that was possible. Anything done outside the workspace in the later steps was NOT \
         undone: shell commands, network calls, git pushes and messages sent still happened. \
         Check the current state before relying on it."
    );
    if let Some(i) = instruction {
        text.push_str("\n\nNew instruction from the owner: ");
        text.push_str(i);
    }
    text
}
