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

/// Tools that only touch the company's own records (results, notes, messages
/// between employees, plans). "Ask me first" is about the owner's files,
/// programs and the outside world, so these never ask because of it. Named one
/// by one: a tool that is not here is asked about. The tests below fail when a
/// new tool of these families has no decision.
const OWN_RECORDS: [&str; 28] = [
    "memory.remember",
    "memory.search",
    "message.escalate",
    "message.mark_handled",
    "message.read_channel",
    "message.read_inbox",
    "message.send",
    "plan.submit",
    // The research notebook and session: rows of the company's database.
    "research.add_claim",
    "research.add_question",
    "research.add_quote",
    "research.add_source",
    "research.check",
    "research.citations",
    "research.cite",
    "research.export",
    "research.finish",
    "research.list",
    "research.start",
    "task.add_link",
    "task.comment",
    "task.get",
    "task.list",
    "task.propose",
    "task.record_result",
    "task.search",
    "task.update_progress",
    "test.record_evidence",
];

/// Everything a job can be told to ask about.
const ANY_KIND: [GrantAction; 6] = [
    GrantAction::Write,
    GrantAction::Delete,
    GrantAction::Execute,
    GrantAction::Network,
    GrantAction::Install,
    GrantAction::Publish,
];

/// Whether the owner's "ask me first" list holds a call of this kind.
fn asks_first(
    must_ask: &[GrantAction],
    tool: &str,
    action: GrantAction,
    goes_online: bool,
) -> bool {
    if action == GrantAction::Read || OWN_RECORDS.contains(&tool) {
        return false;
    }
    let ticked = |kind| must_ask.contains(&kind);
    ticked(action)
        // Whatever goes online, also as a delete or an install of a connected
        // app, and whatever is sent or published.
        || ((goes_online || action == GrantAction::Publish) && ticked(GrantAction::Network))
        // Opening a pull request shows the work to others. Its kind stays
        // "network" for grants, which owners have already given.
        || (tool == "git.open_pull_request" && ticked(GrantAction::Publish))
}

pub(crate) struct JobGrants {
    pub inner: Arc<dyn GrantCheck>,
    pub store: OutcomeStore,
}

#[async_trait]
impl GrantCheck for JobGrants {
    async fn check(&self, call: &GrantCall) -> Result<GrantAnswer, String> {
        // Spares the job lookup when no list could hold the call.
        if !asks_first(&ANY_KIND, &call.tool, call.action, call.goes_online) {
            return self.inner.check(call).await;
        }
        let job = self
            .store
            .of_run(call.run)
            .await
            .map_err(|e| e.to_string())?;
        let Some(job) =
            job.filter(|j| asks_first(&j.must_ask, &call.tool, call.action, call.goes_online))
        else {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::AppCore;
    use aai_tools::ExecEnvironment;

    /// Tools of the same families that do ask, like any other tool.
    const ASKED: [&str; 2] = ["research.fetch", "research.search"];

    #[tokio::test]
    async fn every_tool_about_records_has_a_decision() {
        let dir = tempfile::tempdir().unwrap();
        let core = AppCore::open_in_memory_at(dir.path()).await.unwrap();
        let family = |id: &str| id.split('.').next().unwrap_or_default().to_string();
        let families: Vec<String> = OWN_RECORDS
            .iter()
            .chain(&ASKED)
            .map(|id| family(id))
            .collect();
        let tools = core.tools.descriptors();
        let undecided: Vec<&str> = tools
            .iter()
            .map(|d| d.id.as_str())
            .filter(|id| families.contains(&family(id)))
            .filter(|id| OWN_RECORDS.contains(id) == ASKED.contains(id))
            .collect();
        assert!(
            undecided.is_empty(),
            "decide whether \"ask me first\" covers these: OWN_RECORDS or ASKED: {undecided:?}"
        );
        for d in tools
            .iter()
            .filter(|d| OWN_RECORDS.contains(&d.id.as_str()))
        {
            assert!(
                d.environment != ExecEnvironment::Network,
                "{} goes online, so it must ask",
                d.id
            );
        }
        // Registered only when Windows app testing is set up.
        let optional = ["test.record_evidence"];
        for id in OWN_RECORDS
            .iter()
            .chain(&ASKED)
            .filter(|id| !optional.contains(*id))
        {
            assert!(tools.iter().any(|d| d.id == *id), "no tool is called {id}");
        }
    }

    #[tokio::test]
    async fn every_tool_that_goes_online_is_held_when_online_is_ticked() {
        let dir = tempfile::tempdir().unwrap();
        let core = AppCore::open_in_memory_at(dir.path()).await.unwrap();
        let online: Vec<_> = core
            .tools
            .descriptors()
            .into_iter()
            .filter(|d| d.environment == ExecEnvironment::Network)
            .map(|d| (d.id.clone(), GrantAction::for_tool(d)))
            .collect();
        for wanted in ["research.search", "research.fetch", "web.fetch"] {
            assert!(online.iter().any(|(id, _)| id == wanted), "{wanted}");
        }
        for (id, action) in online {
            assert!(
                asks_first(&[GrantAction::Network], &id, action, true),
                "{id}"
            );
        }
    }

    /// A connected app's tool counts as a delete or an install by its name,
    /// and goes online all the same.
    #[test]
    fn an_online_tool_is_held_whatever_else_it_counts_as() {
        for (tool, action) in [
            ("mcp.github.remove_label", GrantAction::Delete),
            ("mcp.github.add_issue_comment", GrantAction::Install),
        ] {
            assert!(
                asks_first(&[GrantAction::Network], tool, action, true),
                "{tool}"
            );
            assert!(asks_first(&[action], tool, action, true), "{tool}");
            let local = asks_first(&[GrantAction::Network], tool, action, false);
            assert!(!local, "{tool} on this computer does not go online");
        }
    }

    #[test]
    fn opening_a_pull_request_goes_online_and_publishes() {
        let held = |kind| asks_first(&[kind], "git.open_pull_request", GrantAction::Network, true);
        assert!(held(GrantAction::Network));
        assert!(held(GrantAction::Publish));
        assert!(!held(GrantAction::Delete));
        let push = asks_first(
            &[GrantAction::Network],
            "git.push",
            GrantAction::Publish,
            true,
        );
        assert!(push, "pushing goes online");
        let fetch = asks_first(
            &[GrantAction::Publish],
            "web.fetch",
            GrantAction::Network,
            true,
        );
        assert!(!fetch, "reading a page publishes nothing");
    }
}
