//! Work held until the owner allows the start of an outside AI program:
//! which question it waits for, and going on once that is answered.

use super::staffing::staffed_on;
use super::{require_human, right_to_allow};
use crate::AppCore;
use aai_core::id::CompanyId;
use aai_core::{CoreError, CoreResult};
use aai_extagent::chat::chat_digest;
use aai_extagent::{ApprovalRecord, ApprovalScope, ApprovalState};
use aai_runtime::Run;
use aai_security::{Action, Actor, Resource};
use aai_tasks::Task;
use aai_workforce::LaunchWait;
use serde_json::json;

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
    /// First uses the owner said no to that still hold: a changed program is
    /// asked about anew by itself.
    pub async fn ext_agent_refusals(&self) -> CoreResult<Vec<ApprovalRecord>> {
        let store = &self.ext_agents.store;
        let mut holding = Vec::new();
        for no in store.refused_first_uses().await? {
            let Some(stored) = store.get_spec(&no.spec_id).await? else {
                continue;
            };
            if no.spec_digest == stored.spec.digest()? || no.spec_digest == chat_digest(&stored)? {
                holding.push(no);
            }
        }
        Ok(holding)
    }

    /// Take back a "no" to a first use, by asking the same question again.
    /// This allows nothing: until the owner answers, nothing starts. Who may
    /// say yes to it may ask for it.
    pub async fn ext_agent_ask_again(&self, actor: &Actor, id: &str) -> CoreResult<ApprovalRecord> {
        require_human(actor, "be asked again about an external agent")?;
        let refused = self.ext_agent_refusals().await?;
        let Some(no) = refused.into_iter().find(|r| r.id == id) else {
            return Err(CoreError::Conflict(
                "this answer does not hold any more".into(),
            ));
        };
        let saved = self.ext_agents.store.get_spec(&no.spec_id).await?;
        let approval = Resource::Approval {
            company: Some(no.company_id),
            id: Some(no.id.clone()),
        };
        self.security
            .require(actor, right_to_allow(actor, saved.as_ref())?, &approval)
            .await?;
        // Recorded as what it is, not as an approval.
        self.security
            .require_and_record(
                actor,
                Action::CompanyUpdate,
                &Resource::Company(no.company_id),
                json!({ "external_agent": "ask_again", "spec_id": no.spec_id, "approval_id": no.id }),
            )
            .await?;
        Ok(self
            .ext_agents
            .store
            .request_approval(
                no.company_id,
                &no.spec_id,
                &no.spec_digest,
                ApprovalScope::Spec,
                "",
                no.employee_id,
                &no.reason,
            )
            .await?)
    }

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
