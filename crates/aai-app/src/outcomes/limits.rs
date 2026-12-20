//! The limits of an "Own this result" job, enforced in code and never by
//! the prompt:
//!
//! * [`JobLimits`] refuses a model call of the job's task or any of its
//!   subtasks when it could pass the job's spending limit, or when the job
//!   is not running. It sits in front of the company's budget gate, which
//!   still applies.
//! * [`JobGrants`] holds the kinds of action the owner listed under "ask me
//!   first", even where a standing grant or the approval policy would let
//!   them run. It never allows anything.

use super::store::{OutcomeJob, OutcomeStatus, OutcomeStore};
use aai_budget::{BudgetGate, Estimate, format_micros};
use aai_comms::{EntityRefs, NewNotification, NotificationKind, NotificationService, Severity};
use aai_core::id::RunId;
use aai_gateway::CallContext;
use aai_tools::{
    Attendance, GrantAction, GrantAnswer, GrantCall, GrantCheck, GrantRefusal, ToolResult,
};
use aai_workforce::CallLimit;
use async_trait::async_trait;
use std::sync::Arc;

#[derive(Clone)]
pub(crate) struct JobLimits {
    pub store: OutcomeStore,
    pub budget: BudgetGate,
    pub notifications: NotificationService,
}

impl JobLimits {
    /// Tell the owner once per set of limits.
    async fn announce(&self, job: &OutcomeJob, reason: &str) {
        match self.store.note_limit(&job.id, reason).await {
            Ok(true) => {}
            Ok(false) => return,
            Err(e) => {
                tracing::error!(job = %job.id, error = %e, "could not record that a job reached its limit");
                return;
            }
        }
        let note = NewNotification::new(
            NotificationKind::UsageLimitReached,
            Severity::Warning,
            format!("\"{}\" reached its spending limit", job.result),
        )
        .body(reason)
        .entities(EntityRefs {
            task: job.task_id,
            employee: Some(job.employee_id),
            company: Some(job.company_id),
            ..Default::default()
        });
        if let Err(e) = self.notifications.notify(note).await {
            tracing::error!(job = %job.id, error = %e, "could not tell the owner that a job reached its limit");
        }
    }
}

#[async_trait]
impl CallLimit for JobLimits {
    async fn refuse(
        &self,
        ctx: &CallContext,
        estimate: &Estimate,
    ) -> Result<Option<String>, String> {
        let Some(task) = ctx.task_id else {
            return Ok(None);
        };
        let Some(job) = self.store.of_task(task).await.map_err(|e| e.to_string())? else {
            return Ok(None);
        };
        if job.status != OutcomeStatus::Active {
            return Ok(Some(format!(
                "the job \"{}\" is {}",
                job.result,
                job.status.as_str()
            )));
        }
        let root = job.task_id.unwrap_or(task);
        let spent = self.store.spend(root).await.map_err(|e| e.to_string())?;
        let unknown = estimate.cost_micros.is_none() || spent.unpriced > 0;
        let reason = if unknown
            && !self
                .budget
                .allow_unpriced(job.company_id)
                .await
                .map_err(|e| e.to_string())?
        {
            "The price of this model is not known, so the spending limit of this job cannot be \
             checked. Use a model with a known price, or allow models without a price in Budgets."
                .to_string()
        } else if spent.micros >= job.cap_micros
            || spent
                .micros
                .saturating_add(estimate.cost_micros.unwrap_or(0))
                > job.cap_micros
        {
            format!(
                "This job has used {} of its {} limit, and the next step could pass it.",
                format_micros(spent.micros),
                format_micros(job.cap_micros)
            )
        } else {
            return Ok(None);
        };
        self.announce(&job, &reason).await;
        Ok(Some(reason))
    }
}

/// Tools that only write the company's own records (results, notes, messages
/// between employees, plans). "Ask me first" is about the owner's files,
/// programs and the outside world, so these never ask because of it.
const OWN_RECORDS: [&str; 6] = [
    "task.",
    "memory.",
    "message.",
    "plan.",
    "research.",
    "test.",
];

pub(crate) struct JobGrants {
    pub inner: Arc<dyn GrantCheck>,
    pub store: OutcomeStore,
}

#[async_trait]
impl GrantCheck for JobGrants {
    async fn check(&self, call: &GrantCall) -> Result<GrantAnswer, String> {
        if call.action == GrantAction::Read || OWN_RECORDS.iter().any(|p| call.tool.starts_with(p))
        {
            return self.inner.check(call).await;
        }
        let job = self
            .store
            .of_run(call.run)
            .await
            .map_err(|e| e.to_string())?;
        let Some(job) = job.filter(|j| j.must_ask.contains(&call.action)) else {
            return self.inner.check(call).await;
        };
        if let Some(reason) = self.inner.hard_refusal(call) {
            return Ok(GrantAnswer::Refused {
                kind: GrantRefusal::HardRefused,
                reason,
            });
        }
        let reason = format!(
            "you asked to be asked first for this in the job \"{}\"",
            job.result
        );
        Ok(match call.attendance {
            Attendance::Unattended {
                approver_reachable: false,
            } => GrantAnswer::Refused {
                kind: GrantRefusal::NoApproverAvailable,
                reason,
            },
            _ => GrantAnswer::MustAsk { reason },
        })
    }

    fn hard_refusal(&self, call: &GrantCall) -> Option<String> {
        self.inner.hard_refusal(call)
    }

    async fn run_ended(&self, run: RunId) {
        self.inner.run_ended(run).await;
    }

    async fn call_finished(&self, grant_id: &str, result: &ToolResult) {
        self.inner.call_finished(grant_id, result).await;
    }
}
