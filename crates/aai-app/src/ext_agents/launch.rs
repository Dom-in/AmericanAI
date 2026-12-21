//! Work held until the owner allows the start of an outside AI program:
//! which question it waits for, and going on once that is answered.

use super::staffing::staffed_on;
use crate::AppCore;
use aai_core::CoreResult;
use aai_core::id::CompanyId;
use aai_extagent::{ApprovalRecord, ApprovalScope, ApprovalState};
use aai_runtime::Run;
use aai_tasks::Task;
use aai_workforce::LaunchWait;

/// The question `check_launch` asks for this task as things are now: the
/// first use of the program's present settings in the company, then the
/// single launch where every change is asked about.
pub(super) async fn wait_of(core: &AppCore, task: &Task) -> CoreResult<LaunchWait> {
    let Some(employee) = task.assignee else {
        return Ok(LaunchWait::NotAsked);
    };
    let Some(agent) = staffed_on(&core.db, employee).await? else {
        return Ok(LaunchWait::NotAsked);
    };
    let store = &core.ext_agents.store;
    let Some(stored) = store.get_spec(&agent).await? else {
        return Ok(LaunchWait::NotAsked);
    };
    let digest = stored.spec.digest()?;
    let first = store
        .find_approval(
            task.company,
            &agent,
            &digest,
            ApprovalScope::Spec,
            "",
            employee,
        )
        .await?;
    let once = store
        .find_approval(
            task.company,
            &agent,
            &digest,
            ApprovalScope::Launch,
            &task.id.to_string(),
            employee,
        )
        .await?;
    let pending = |a: &Option<ApprovalRecord>| {
        a.as_ref()
            .is_some_and(|a| a.state == ApprovalState::Pending)
    };
    Ok(if pending(&first) || pending(&once) {
        LaunchWait::Unanswered
    } else if first.is_some() {
        LaunchWait::Answered
    } else {
        LaunchWait::NotAsked
    })
}

impl AppCore {
    /// The owner said yes or no: the work that waited for it goes on, to
    /// start or to be stopped with that reason.
    pub(super) async fn go_on_after_launch_answer(&self, answer: &ApprovalRecord) {
        match self.held_launches(answer.company_id).await {
            Ok(held) => {
                for run in held {
                    // This is new: the brake counts from here.
                    self.work.moved(run.id);
                }
            }
            Err(e) => tracing::warn!(error = %e, "could not read the work held for an answer"),
        }
        self.continue_answered_launches(answer.company_id).await;
    }

    /// How many of these questions wait for the owner.
    pub(crate) async fn launch_questions(&self, company: Option<CompanyId>) -> CoreResult<usize> {
        let asked = self.ext_agents.store.pending_approvals().await?;
        let of = |a: &&ApprovalRecord| company.is_none_or(|c| a.company_id == c);
        Ok(asked.iter().filter(of).count())
    }

    async fn held_launches(&self, company: CompanyId) -> CoreResult<Vec<Run>> {
        let mut held = self.engine.waiting_for_approval().await?;
        held.retain(|r| r.company_id == Some(company) && r.state.awaiting_approval.is_none());
        Ok(held)
    }

    /// Start the work in `company` whose launch was answered. What has no
    /// room now is looked at again when a worker of the company ends.
    pub(crate) async fn continue_answered_launches(&self, company: CompanyId) {
        if self.is_stopped() {
            return;
        }
        let held = match self.held_launches(company).await {
            Ok(held) => held,
            Err(e) => {
                tracing::warn!(error = %e, "could not read the work held for an answer");
                return;
            }
        };
        for run in held {
            if let (false, Some(why)) = self.continue_if_decided(&run).await {
                tracing::debug!(run = %run.id, why, "work held for a launch does not go on yet");
            }
        }
    }
}
