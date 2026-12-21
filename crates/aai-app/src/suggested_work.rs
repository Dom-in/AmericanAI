//! Suggested work: after an employee finishes a task, it may suggest the
//! next one. Off for every company until its owner switches it on.
//!
//! A background pass asks at most one employee per company, about one task
//! it finished, with one model call. That call is an employee's unattended
//! call like any other: the employee's own model chain, behind the same
//! budget gate as its runs, and never while the emergency stop, the
//! company's Stop or an owner pause holds it. The daily limit is taken from
//! the database before the call (see `aai_assistant::staff`).
//!
//! The question offers no tool that does anything. The answer becomes a
//! staff proposal (`StaffAction::AddTask`): the owner adds it, which puts an
//! unstarted task in the backlog, or dismisses it.
//!
//! Employees who work through another app (an external agent CLI) are not
//! asked: they have no model here, and another one is never used instead.

use crate::AppCore;
use crate::run_hooks::{ContextDirectory, FallbackModels};
use aai_assistant::staff::{
    MAX_SUGGESTIONS_PER_DAY, SUGGESTION_MAX_TOKENS, SuggestionCheck, SuggestionClaim,
    SuggestionOutcome,
};
use aai_assistant::{StaffFilter, StaffProposal, StaffProposalKind, StaffProposalStatus};
use aai_core::id::{CompanyId, EmployeeId};
use aai_core::{CoreError, CoreResult, Event, EventKind};
use aai_gateway::{CallContext, ChatRequest, ChatResponse};
use aai_org::{Employee, EmploymentStatus};
use aai_runtime::{ModelClient, ModelFailure, ModelNeeds};
use aai_security::{Action, Actor, Resource};
use aai_tasks::Task;
use aai_workforce::{BUDGET_BLOCKED, BudgetedModels, EmployeeDirectory};
use chrono::{DateTime, Utc};
use serde::Serialize;
use serde_json::json;
use std::sync::Arc;
use std::time::Duration;

/// How the calls are labelled in usage.
pub const PURPOSE: &str = "suggested_work";

/// What the Suggested work section shows.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SuggestedWork {
    pub company_id: CompanyId,
    pub enabled: bool,
    /// Questions allowed in a rolling day, and how many were used.
    pub daily_limit: u32,
    pub used_today: u32,
    pub max_daily_limit: u32,
    /// Waiting for the owner, newest first.
    pub waiting: Vec<StaffProposal>,
    pub last_check: Option<LastCheck>,
}

/// The newest question and what became of it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LastCheck {
    /// `None` when the employee was removed since.
    pub employee_name: Option<String>,
    pub outcome: SuggestionOutcome,
    pub detail: Option<String>,
    pub at: DateTime<Utc>,
}

impl AppCore {
    /// The switch, today's use and what waits, for whoever may view the company.
    pub async fn suggested_work(
        &self,
        actor: &Actor,
        company: CompanyId,
    ) -> CoreResult<SuggestedWork> {
        self.org.get_company(company).await?;
        self.security
            .require(actor, Action::CompanyView, &Resource::Company(company))
            .await?;
        let settings = self.assistant.suggestion_settings(company).await?;
        let (used_today, last) = self.assistant.suggestion_checks_today(company).await?;
        let waiting = self
            .assistant
            .staff_proposals(StaffFilter {
                status: Some(StaffProposalStatus::Pending),
                company: Some(company),
                limit: 100,
            })
            .await?
            .into_iter()
            .filter(|p| p.kind == StaffProposalKind::AddTask)
            .collect();
        let last_check = match last {
            None => None,
            Some(c) => Some(LastCheck {
                employee_name: match c.employee_id {
                    Some(e) => Some(self.org.get_employee(e).await?.name),
                    None => None,
                },
                outcome: c.outcome,
                detail: c.detail,
                at: c.created_at,
            }),
        };
        Ok(SuggestedWork {
            company_id: company,
            enabled: settings.enabled,
            daily_limit: settings.daily_limit,
            used_today,
            max_daily_limit: MAX_SUGGESTIONS_PER_DAY,
            waiting,
            last_check,
        })
    }

    /// Switch suggestions on or off for `company`. Switching on allows model
    /// calls that may cost money, so it is a signed-in person's decision,
    /// authorised and audited as a change to the company.
    pub async fn suggested_work_set(
        &self,
        actor: &Actor,
        company: CompanyId,
        enabled: bool,
        daily_limit: u32,
    ) -> CoreResult<SuggestedWork> {
        if !actor.is_human() {
            return Err(CoreError::PermissionDenied(
                "only a signed-in person can change suggested work".into(),
            ));
        }
        self.org.get_company(company).await?;
        if !(1..=MAX_SUGGESTIONS_PER_DAY).contains(&daily_limit) {
            return Err(CoreError::Invalid(format!(
                "the daily limit must be between 1 and {MAX_SUGGESTIONS_PER_DAY}"
            )));
        }
        self.security
            .require_and_record(
                actor,
                Action::CompanyUpdate,
                &Resource::Company(company),
                json!({ "suggested_work": { "enabled": enabled, "daily_limit": daily_limit } }),
            )
            .await?;
        self.assistant
            .set_suggestion_settings(company, enabled, daily_limit)
            .await?;
        self.suggested_work(actor, company).await
    }

    /// One pass: per company that switched suggestions on, at most one
    /// question. Returns the questions asked. A company that fails is logged
    /// and does not hold up the others.
    pub async fn suggested_work_pass(&self) -> CoreResult<Vec<SuggestionCheck>> {
        let mut asked = Vec::new();
        for company in self.assistant.suggestion_companies().await? {
            if self.ensure_running().is_err() {
                break;
            }
            match self.suggest_for(company).await {
                Ok(check) => asked.extend(check),
                Err(e) => {
                    tracing::warn!(company = %company, error = %e, "suggested work pass failed");
                }
            }
        }
        Ok(asked)
    }

    async fn suggest_for(&self, company: CompanyId) -> CoreResult<Option<SuggestionCheck>> {
        for id in self.assistant.suggestion_candidates(company).await? {
            let task = self.tasks.get_task(id).await?;
            let Some(assignee) = task.assignee else {
                continue;
            };
            let employee = self.org.get_employee(assignee).await?;
            if let Some(why) = self.may_not_ask(&employee).await {
                tracing::debug!(employee = %assignee, reason = %why, "not asked for a suggestion");
                continue;
            }
            return match self.assistant.claim_suggestion(&task).await? {
                SuggestionClaim::Granted(check) => {
                    let (outcome, detail, model) = self.ask(&task, &employee).await;
                    self.assistant
                        .finish_suggestion(check, outcome, detail.as_deref(), model.as_deref())
                        .await
                        .map(Some)
                }
                SuggestionClaim::AlreadyAsked => continue,
                SuggestionClaim::Off
                | SuggestionClaim::LimitReached
                | SuggestionClaim::EnoughWaiting => Ok(None),
            };
        }
        Ok(None)
    }

    /// Why `employee` must not be asked now. Unknown counts as no.
    async fn may_not_ask(&self, employee: &Employee) -> Option<String> {
        if let Err(e) = self.ensure_running() {
            return Some(e.to_string());
        }
        if let Err(e) = self.ensure_company_running(employee.company_id).await {
            return Some(e.to_string());
        }
        if matches!(
            employee.status,
            EmploymentStatus::Suspended
                | EmploymentStatus::Retired
                | EmploymentStatus::OnBreak
                | EmploymentStatus::Offline
        ) {
            return Some(format!("the employee is {}", employee.status));
        }
        match self.org.is_paused(employee.id).await {
            Ok(None) => {}
            Ok(Some(why)) => return Some(aai_workforce::describe_pause(&why)),
            Err(e) => return Some(format!("the pause check failed: {e}")),
        }
        match crate::ext_agents::staffed_on(&self.db, employee.id).await {
            Ok(None) => None,
            Ok(Some(agent)) => Some(format!("works through {agent}")),
            Err(e) => Some(format!("the staffing check failed: {e}")),
        }
    }

    /// Ask, and keep what comes back. Every way this can end is an outcome
    /// with its reason, never an error: the question was already counted.
    async fn ask(
        &self,
        task: &Task,
        employee: &Employee,
    ) -> (SuggestionOutcome, Option<String>, Option<String>) {
        use SuggestionOutcome as O;
        let request = match self.assistant.suggestion_request(task, employee).await {
            Ok(r) => r,
            Err(e) => return (O::Failed, Some(e.to_string()), None),
        };
        // The emergency stop ends a call that is under way.
        let stop = self.cancellation.app_token();
        let answer = tokio::select! {
            biased;
            () = stop.cancelled() => {
                return (O::Dropped, Some("emergency stop is engaged".into()), None);
            }
            a = self.call_as(employee.id, &request) => a,
        };
        let (model, answer) = match answer {
            Ok(a) => a,
            Err(f) if f.code == BUDGET_BLOCKED => return (O::Blocked, Some(f.message), None),
            Err(f) => return (O::Failed, Some(f.message), None),
        };
        // What held when the question went out may not hold any more.
        match self.assistant.suggestion_settings(task.company).await {
            Ok(s) if s.enabled => {}
            Ok(_) => {
                return (
                    O::Dropped,
                    Some("switched off meanwhile".into()),
                    Some(model),
                );
            }
            Err(e) => return (O::Failed, Some(e.to_string()), Some(model)),
        }
        if let Some(why) = self.may_not_ask(employee).await {
            return (O::Dropped, Some(why), Some(model));
        }
        match self
            .assistant
            .keep_suggestion(task, employee, &answer)
            .await
        {
            Ok(None) => (O::Nothing, None, Some(model)),
            Ok(Some(p)) => {
                // The title is a model's text: it stays on the card.
                self.bus.publish(Event::new(
                    EventKind::CompanyUpdated,
                    format!("{} suggested a next task", employee.name),
                    json!({
                        "company_id": task.company, "employee_id": employee.id,
                        "proposal_id": p.id, "change": "work_suggested",
                    }),
                ));
                (O::Suggested, None, Some(model))
            }
            Err(
                e @ (CoreError::Invalid(_)
                | CoreError::Conflict(_)
                | CoreError::Refused(_)
                | CoreError::NotFound { .. }),
            ) => (O::Dropped, Some(e.to_string()), Some(model)),
            Err(e) => (O::Failed, Some(e.to_string()), Some(model)),
        }
    }

    /// One call on the employee's own model, through the same budget gate and
    /// fallback rules as its runs. No second model is tried.
    async fn call_as(
        &self,
        employee: EmployeeId,
        request: &ChatRequest,
    ) -> Result<(String, ChatResponse), ModelFailure> {
        let unusable =
            |why: String| ModelFailure::new(aai_runtime::FailureKind::NoRoute, "no_profile", why);
        let policy = ContextDirectory::new(Arc::new(self.staff.clone()))
            .profile(employee)
            .await
            .map_err(|e| unusable(e.to_string()))?
            .ok_or_else(|| unusable("the employee no longer exists".into()))?
            .model_policy;
        let models = BudgetedModels::new(
            Arc::new(FallbackModels::new(&self.db, self.router.clone())),
            self.budget.clone(),
            self.gateway.clone(),
            &self.db,
        )
        .with_events(self.bus.clone());
        let needs = ModelNeeds {
            tools: true,
            vision: false,
            task_kind: Some(PURPOSE.into()),
            policy,
        };
        let tokens = request.estimate_tokens() + SUGGESTION_MAX_TOKENS;
        let model = models.select(&needs, tokens, &[]).await?;
        let ctx = CallContext {
            employee_id: Some(employee),
            // Not the finished task's: its cost is settled.
            task_id: None,
            purpose: Some(PURPOSE.into()),
            run_id: None,
            run_step: None,
            by_owner: None,
        };
        let answer = models.call(&model, request, &ctx).await?;
        Ok((model.model_id, answer))
    }

    /// The background tick. The first pass waits one interval, so startup
    /// recovery goes first.
    pub(crate) fn spawn_suggested_work(&self, every: Duration) {
        let core = self.clone();
        tokio::spawn(async move {
            let mut tick = tokio::time::interval_at(tokio::time::Instant::now() + every, every);
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                tick.tick().await;
                match core.suggested_work_pass().await {
                    Ok(asked) if !asked.is_empty() => {
                        tracing::info!(count = asked.len(), "asked employees for a next task")
                    }
                    Ok(_) => {}
                    Err(e) => tracing::warn!(error = %e, "suggested work pass failed"),
                }
            }
        });
    }
}
