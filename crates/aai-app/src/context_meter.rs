//! What an employee is holding in its context, and "Compact now".
//!
//! The meter measures the request the run's next step would send, built by
//! the engine itself, so it shows what the shaping really leaves in. Counts
//! come from a character estimate and are labelled so; the model's size is
//! shown only when it is known.
//!
//! "Compact now" sends the older messages as a short summary from the next
//! request on. The summary is cut from the messages themselves: no model is
//! called and nothing is spent. The stored conversation is not changed. It
//! is authorised and audited as `run.compact`.

use crate::AppCore;
use crate::change_audit::ChangeRecord;
use aai_context::{ContextMeasure, CountSource, HeuristicCounter, measure_context};
use aai_core::id::{EmployeeId, RunId};
use aai_core::{CoreError, CoreResult};
use aai_runtime::{AgentStatus, CompactionReach, Run};
use aai_security::{Action, Actor, Resource};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;

/// How many of an employee's latest runs are looked at for one under way.
const RECENT_RUNS: i64 = 50;

/// Tools (as named in a request) whose result is the content of a file.
const FILE_TOOLS: [&str; 2] = ["fs_read", "code_read_range"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContextTarget {
    Run(RunId),
    /// The employee's work under way, if there is any.
    Employee(EmployeeId),
}

#[derive(Debug, Clone, Serialize)]
pub struct ContextMeter {
    pub run_id: RunId,
    pub employee_id: EmployeeId,
    pub status: AgentStatus,
    pub executing: bool,
    /// What the next request holds. `None` when the employee works through
    /// an outside program, which keeps its own context.
    pub measure: Option<ContextMeasure>,
    /// Whether the token counts are estimates.
    pub estimated: bool,
    pub model_id: Option<String>,
    /// The most the model takes, when known.
    pub window_tokens: Option<u32>,
    /// Older messages that do not fit the model and are left out.
    pub omitted_messages: usize,
    /// About how many tokens compacting now would free. `None`: too little.
    pub can_free_tokens: Option<u32>,
    /// Asked for; done at the run's next step.
    pub compact_requested: bool,
    pub compacted_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CompactWhen {
    Now,
    NextStep,
}

#[derive(Debug, Clone, Copy, Serialize)]
pub struct CompactResult {
    pub when: CompactWhen,
    /// An estimate.
    pub frees_tokens: u32,
}

impl AppCore {
    /// The meter for a run, or for the work an employee has under way
    /// (`None` when it has none).
    pub async fn context_meter(
        &self,
        actor: &Actor,
        target: ContextTarget,
    ) -> CoreResult<Option<ContextMeter>> {
        let run = match target {
            ContextTarget::Run(id) => {
                let run = self.engine.store().get(id).await?;
                self.require_run(actor, Action::RunView, run.id, run.employee_id)
                    .await?;
                run
            }
            ContextTarget::Employee(id) => {
                let resource = Resource::Employee {
                    company: self.org.get_employee(id).await?.company_id,
                    employee: Some(id),
                };
                self.security
                    .require(actor, Action::EmployeeView, &resource)
                    .await?;
                match self.run_under_way(id).await? {
                    Some(run) => run,
                    None => return Ok(None),
                }
            }
        };
        let outside = self.works_outside(&run).await?;
        let c = self.engine.run_context(run.id).await?;
        let measure = (!outside).then(|| {
            measure_context(&c.request, &HeuristicCounter, &|tool| {
                FILE_TOOLS.contains(&tool)
            })
        });
        let model = c.run.state.current_model;
        Ok(Some(ContextMeter {
            run_id: run.id,
            employee_id: run.employee_id,
            status: c.run.status,
            executing: self.engine.is_executing(run.id),
            estimated: measure
                .as_ref()
                .is_none_or(|m| m.source == CountSource::Estimate),
            measure,
            window_tokens: model.as_ref().and_then(|m| m.context_window),
            model_id: model.map(|m| m.model_id),
            omitted_messages: if outside { 0 } else { c.omitted },
            can_free_tokens: c.offer.filter(|_| !outside).map(|o| o.frees_tokens),
            compact_requested: c.requested,
            compacted_at: c.run.state.compaction.map(|m| m.at),
        }))
    }

    /// Condense the run's older messages, as `actor`, a person allowed
    /// `run.compact` in the run's company. Audited.
    pub async fn context_compact(&self, actor: &Actor, run_id: RunId) -> CoreResult<CompactResult> {
        let run = self.engine.store().get(run_id).await?;
        let company = self
            .require_run(actor, Action::RunCompact, run.id, run.employee_id)
            .await?;
        if self.works_outside(&run).await? {
            return Err(CoreError::Conflict(
                "this employee works through an outside program, which manages its own context"
                    .into(),
            ));
        }
        let (offer, reach) = self.engine.compact_now(run_id).await?;
        let when = match reach {
            CompactionReach::Now => CompactWhen::Now,
            CompactionReach::NextStep => CompactWhen::NextStep,
        };
        let mut change = ChangeRecord::new(Action::RunCompact.as_str(), "run")
            .id(run_id)
            .details(json!({
                "when": when,
                "messages": offer.messages,
                "frees_tokens_estimate": offer.frees_tokens,
            }));
        if let Some(c) = company {
            change = change.company(c);
        }
        self.record_change(actor, change).await;
        Ok(CompactResult {
            when,
            frees_tokens: offer.frees_tokens,
        })
    }

    /// The employee's run being worked on, else its latest unfinished one.
    async fn run_under_way(&self, employee: EmployeeId) -> CoreResult<Option<Run>> {
        let mut open: Vec<Run> = self
            .engine
            .store()
            .list_for_employee(employee, RECENT_RUNS)
            .await?
            .into_iter()
            .filter(|r| !r.status.is_terminal())
            .collect();
        let at = open
            .iter()
            .position(|r| self.engine.is_executing(r.id))
            .unwrap_or(0);
        Ok((!open.is_empty()).then(|| open.swap_remove(at)))
    }

    async fn works_outside(&self, run: &Run) -> CoreResult<bool> {
        Ok(crate::ext_agents::staffed_on(&self.db, run.employee_id)
            .await?
            .is_some())
    }
}
