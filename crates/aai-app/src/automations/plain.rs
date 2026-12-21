//! Automations written in plain words: "Every Monday at 9, summarise open
//! PRs" becomes a task an employee gets on that schedule.
//!
//! Three steps, and only the last one changes anything:
//!
//! 1. [`AppCore::schedule_phrase_read`] takes the sentence apart in code
//!    (`aai_automation::phrase`). No model is asked.
//! 2. [`AppCore::scheduled_task_preview`] says what confirming would mean:
//!    the next runs from the engine's own schedule code, the estimated cost
//!    of a run and of a month, and what the employee may use.
//! 3. [`AppCore::automation_create_scheduled_task`] saves exactly the draft
//!    that was previewed, authorised and audited like any automation. It is
//!    switched on only when the owner says so.
//!
//! The automation grants nothing: the employee works with the permissions,
//! budgets, pauses and approvals that already apply to every task.

use super::calendar::MONTH_COUNT_CAP;
use super::checks::CheckSource;
use super::model::ModelPick;
use super::{automation_action, automation_resource};
use crate::AppCore;
use crate::task_cost::{CostPreview, CostRange, TokenBasis};
use aai_automation::phrase::{self, Phrase, PhraseProblem};
use aai_automation::schedule::CompiledSchedule;
use aai_automation::template::is_templated;
use aai_automation::{Schedule, ScheduleSpec, Step, Trigger, Workflow, WorkflowSpec};
use aai_core::id::{CompanyId, EmployeeId};
use aai_core::{CoreError, CoreResult};
use aai_security::Actor;
use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;

/// Runs a preview lists.
pub const NEXT_RUNS: usize = 3;
/// Longest task title taken from the sentence, in characters.
const TITLE_CHARS: usize = 100;

/// What the reader made of a sentence.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum PhraseReading {
    Understood(Phrase),
    /// Nothing was assumed; the screen says what is missing.
    Problem {
        problem: PhraseProblem,
    },
}

/// A task on a schedule, as the owner is about to confirm it.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct ScheduledTaskDraft {
    pub company_id: CompanyId,
    /// Who gets the task each time; without one it waits on the board.
    #[serde(default)]
    pub employee_id: Option<EmployeeId>,
    /// What to do, in the owner's words.
    pub task: String,
    pub spec: ScheduleSpec,
    /// The owner's IANA zone, so "9:00" means nine where they are.
    pub timezone: String,
    /// Look here first, and give the task only when something changed.
    #[serde(default)]
    pub check: Option<CheckSource>,
    /// The model for this work, instead of the employee's usual one.
    #[serde(default)]
    pub model: Option<ModelPick>,
}

/// What confirming a [`ScheduledTaskDraft`] would mean.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ScheduledTaskPreview {
    /// The next [`NEXT_RUNS`] fire times, from the scheduler's own code.
    pub next_runs: Vec<DateTime<Utc>>,
    /// Runs in the next 30 days.
    pub runs_per_month: u64,
    /// The estimated cost of one run, with its basis.
    pub cost: CostPreview,
    /// One run's range times [`Self::runs_per_month`], when that range comes
    /// from finished tasks. A single model call is too little of a run to
    /// multiply into a month, so then there is none.
    pub month: Option<CostRange>,
    /// Tools the employee may use today. The schedule adds none.
    pub tools: Vec<String>,
    /// The owner's reason when the employee is paused: the task then waits.
    pub paused: Option<String>,
}

impl AppCore {
    /// Read a schedule and a task from a sentence, without a model.
    pub fn schedule_phrase_read(&self, text: &str) -> PhraseReading {
        match phrase::parse(text) {
            Ok(p) => PhraseReading::Understood(p),
            Err(problem) => PhraseReading::Problem { problem },
        }
    }

    /// What confirming `draft` would mean. Changes nothing; asks for the
    /// same right as saving it, since it shows the company's employee.
    pub async fn scheduled_task_preview(
        &self,
        actor: &Actor,
        draft: &ScheduledTaskDraft,
    ) -> CoreResult<ScheduledTaskPreview> {
        let company = Some(draft.company_id);
        self.security
            .require(
                actor,
                automation_action(company),
                &automation_resource(company),
            )
            .await?;
        let (_, compiled) = self.check_scheduled_task(draft).await?;
        let now = aai_core::now();
        let mut next_runs = Vec::with_capacity(NEXT_RUNS);
        let mut after = now;
        while next_runs.len() < NEXT_RUNS
            && let Some(at) = compiled.next_after(after)
        {
            next_runs.push(at);
            after = at;
        }
        let runs_per_month = compiled
            .between(now, now + Duration::days(30), MONTH_COUNT_CAP)
            .len() as u64;
        let (title, details) = title_and_details(&draft.task);
        let cost = self
            .new_task_cost_preview(
                draft.company_id,
                draft.employee_id,
                &format!("{title}\n\n{details}"),
                draft.model.as_ref().map(ModelPick::to_ref).as_ref(),
            )
            .await?;
        let from_history = matches!(cost.basis, TokenBasis::PastTasks { .. });
        let (tools, paused) = match draft.employee_id {
            Some(e) => (
                self.org.effective_tools(e).await?,
                self.org.is_paused(e).await?.map(|why| why.reason),
            ),
            None => (Vec::new(), None),
        };
        Ok(ScheduledTaskPreview {
            next_runs,
            runs_per_month,
            month: from_history
                .then_some(cost.cost)
                .flatten()
                .map(|c| CostRange {
                    low_usd: c.low_usd * runs_per_month as f64,
                    high_usd: c.high_usd * runs_per_month as f64,
                }),
            cost,
            tools,
            paused,
        })
    }

    /// Save a confirmed draft as an automation. `enable` is the owner's
    /// choice to switch it on now; otherwise it waits switched off.
    pub async fn automation_create_scheduled_task(
        &self,
        actor: &Actor,
        draft: &ScheduledTaskDraft,
        enable: bool,
    ) -> CoreResult<Workflow> {
        let company = Some(draft.company_id);
        // Before the draft is looked up, so a refusal says nothing about
        // whether the company or the employee exists.
        self.security
            .require(
                actor,
                automation_action(company),
                &automation_resource(company),
            )
            .await?;
        let (schedule, _) = self.check_scheduled_task(draft).await?;
        // Looked at before anything is saved, so a mistyped address shows now.
        let first = match &draft.check {
            Some(source) => Some(
                self.first_look(draft.company_id, draft.employee_id, source)
                    .await?,
            ),
            None => None,
        };
        let model = match &draft.model {
            Some(pick) => Some(self.checked_model(draft.employee_id, pick).await?),
            None => None,
        };
        let (title, details) = title_and_details(&draft.task);
        let mut spec = task_workflow(
            &title,
            draft.company_id,
            draft.employee_id,
            schedule,
            (&title, &details),
        );
        spec.description = "Written by you in plain words.".into();
        // With a model of its own it is switched on once that is saved, so it
        // can never start with another one.
        spec.enabled = enable && model.is_none();
        spec.pre_check = first.as_ref().map(|f| f.source.pre_check());
        self.security
            .require_and_record(
                actor,
                automation_action(company),
                &automation_resource(company),
                json!({ "automation": "create", "via": "plain_words", "name": title, "enabled": enable, "check": first.as_ref().map(|f| &f.source), "model": draft.model }),
            )
            .await?;
        let outcome = self.automation.create(spec).await.map_err(CoreError::from);
        self.audit_automation_failure(actor, company, "create", &outcome)
            .await;
        let wf = outcome?;
        if let Some(first) = &first
            && let Err(e) = self.keep_first_look(wf.id, first).await
        {
            // It still works: its first check looks again and records that.
            tracing::error!(workflow = %wf.id, error = %e, "could not keep an automation's first look");
        }
        if let Some(model) = &model {
            self.automation_models().set(wf.id, model).await?;
            if enable {
                return Ok(self.automation.enable(wf.id).await?);
            }
        }
        Ok(wf)
    }

    /// The company exists, the employee works there, the schedule fires.
    async fn check_scheduled_task(
        &self,
        draft: &ScheduledTaskDraft,
    ) -> CoreResult<(Schedule, CompiledSchedule)> {
        if draft.task.trim().is_empty() {
            return Err(CoreError::Invalid("say what should be done".into()));
        }
        if draft.task.chars().count() > phrase::MAX_CHARS {
            return Err(CoreError::Invalid(format!(
                "the task is longer than {} characters",
                phrase::MAX_CHARS
            )));
        }
        // The engine would fill `{{ ... }}` in at run time, or fail on it.
        if is_templated(&draft.task) {
            return Err(CoreError::Invalid(
                "the task cannot contain \"{{ ... }}\"".into(),
            ));
        }
        self.org.get_company(draft.company_id).await?;
        if let Some(id) = draft.employee_id {
            let employee = self.org.get_employee(id).await?;
            if employee.company_id != draft.company_id {
                return Err(CoreError::Invalid(
                    "the employee works in another company".into(),
                ));
            }
            if !employee.is_employed() {
                return Err(CoreError::Invalid(format!(
                    "{} no longer works here",
                    employee.name
                )));
            }
        }
        let schedule = Schedule::new(draft.spec.clone()).in_timezone(draft.timezone.trim());
        let compiled = schedule
            .compile()
            .map_err(|e| CoreError::Invalid(format!("the schedule is not valid: {}", e.0)))?;
        Ok((schedule, compiled))
    }
}

/// A workflow that adds one ready task each time the schedule fires.
pub(crate) fn task_workflow(
    name: &str,
    company: CompanyId,
    assignee: Option<EmployeeId>,
    schedule: Schedule,
    (title, description): (&str, &str),
) -> WorkflowSpec {
    let mut params = json!({ "title": title, "description": description, "status": "ready" });
    if let Some(assignee) = assignee {
        params["assignee_id"] = json!(assignee);
    }
    let mut spec = WorkflowSpec::new(
        name,
        Trigger::Schedule { schedule },
        vec![Step::action("create", "task.create", params).named("Add the task")],
    );
    spec.company = Some(company);
    spec
}

/// A short task is its own title. A long one keeps its full text as the
/// description under a title cut at a word.
fn title_and_details(task: &str) -> (String, String) {
    let task = task.trim();
    let first = task.lines().next().unwrap_or_default().trim();
    if first.chars().count() <= TITLE_CHARS {
        let rest = task[first.len()..].trim();
        return (first.to_string(), rest.to_string());
    }
    let cut: String = first.chars().take(TITLE_CHARS).collect();
    let cut = cut.rsplit_once(' ').map_or(cut.as_str(), |(head, _)| head);
    (format!("{cut}…"), task.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_short_task_is_its_title_and_a_long_one_keeps_every_word() {
        assert_eq!(
            title_and_details(" Summarise open PRs "),
            ("Summarise open PRs".into(), String::new())
        );
        assert_eq!(
            title_and_details("Summarise open PRs\nOnly ours."),
            ("Summarise open PRs".into(), "Only ours.".into())
        );
        let long = "Zażółć gęślą jaźń ".repeat(20);
        let (title, details) = title_and_details(&long);
        assert!(title.chars().count() <= TITLE_CHARS + 1, "{title}");
        assert!(title.ends_with('…'));
        assert_eq!(details, long.trim());
    }
}
