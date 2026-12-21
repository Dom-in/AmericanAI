//! Automations: workflows the engine in `aai-automation` runs on a schedule,
//! on an event or by hand, doing real work through
//! [`aai_workforce::WorkforceActions`] (tasks, assignments, notifications,
//! messages).
//!
//! Everything a person decides here is authorised and audited by the
//! security service before it is applied: creating, switching on or off,
//! deleting, running by hand and cancelling (`company.update` on the
//! automation's company, `settings.change` for one that belongs to no
//! company), and approving or rejecting a held step (by the step's risk,
//! like a held tool call). An automation acts as the system, never as the
//! owner, and cannot approve anything itself.

mod ask;
pub mod calendar;
mod checks;
pub mod github;
mod hooks;
mod model;
pub mod plain;
mod run_options;
pub mod skill_schedule;
pub mod templates;
mod wiring;
pub(crate) use wiring::AUTOMATION_SECRET_PREFIX;

pub use aai_automation::ask::{AskStep, Unanswered};
pub use aai_automation::hooks::{HookAction, HookSpec, OwnerEvent};
pub(crate) use calendar::RunCostFromHistory;
pub(crate) use checks::{CHECK_TIMEOUT, LateChecks};
pub use checks::{
    CheckChoices, CheckFile, CheckProblem, CheckRepository, CheckResult, CheckRunView, CheckSource,
    CheckView,
};
pub(crate) use hooks::{HookActions, LateEngine, hook_catalog};
pub(crate) use model::Turn;
pub use model::{AutomationModels, ModelPick, ModelState, ModelView};
pub use run_options::{RunAfterView, SourceState};
pub(crate) use wiring::{AutomationSecrets, LateWorkStarter};

// What the command layer needs without depending on the engine crates itself.
pub use aai_automation::{
    PendingApproval as AutomationApproval, RunDetail as AutomationRunDetail, RunOptions, Workflow,
    WorkflowId, WorkflowRun, WorkflowRunId,
};
pub use aai_workforce::AutomationHandle;

use crate::AppCore;
use aai_automation::{
    PendingApproval, RunDetail, RunFilter, RunStatus, StepKind, Trigger, TriggerOutcome,
    VerificationDecision, WorkflowFilter, WorkflowStats,
};
use aai_core::id::CompanyId;
use aai_core::{CoreError, CoreResult, RiskLevel};
use aai_security::{
    Action, Actor, ApproverRequirement, AuditEntry, AuditOutcome, HeldAction, Resource, Verdict,
};
use aai_workforce::WorkforceActions;
use chrono::{DateTime, Utc};
use serde::Serialize;
use serde_json::json;
use std::collections::HashMap;
use templates::Availability;

/// One starter in the gallery.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AutomationTemplateView {
    pub key: String,
    pub name: String,
    pub description: String,
    pub category: String,
    pub trigger: String,
    /// Step names, in definition order.
    pub steps: Vec<String>,
    pub availability: Availability,
}

/// One automation with its record.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AutomationView {
    pub workflow: Workflow,
    pub company_name: Option<String>,
    pub trigger: String,
    pub availability: Availability,
    pub stats: WorkflowStats,
    /// The next scheduled time, for an enabled scheduled automation.
    pub next_run_at: Option<DateTime<Utc>>,
    pub run_options: RunOptions,
    /// The automation it runs after, instead of on its own trigger.
    pub run_after: Option<RunAfterView>,
    /// What it looks at before it starts its work, when it does.
    pub check: Option<CheckView>,
    /// The model its work uses instead of the employee's usual one.
    pub model: Option<ModelView>,
    /// It gives an employee a task, so a model can be chosen for it.
    pub can_choose_model: bool,
    /// It gives an employee a task on a schedule, so it can look first.
    pub can_check: bool,
}

/// A run with the name of its automation.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AutomationRunView {
    pub run: WorkflowRun,
    pub workflow_name: String,
    /// What the look before the work came to, for a run that had one.
    pub check: Option<CheckRunView>,
}

/// What "Run now" did.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RunNowOutcome {
    pub run: Option<WorkflowRun>,
    /// Why no run was started, in words.
    pub skipped: Option<String>,
}

impl AppCore {
    /// Start the automation engine: settle runs interrupted by the last
    /// shutdown, then schedule, listen for events and execute runs until the
    /// handle is shut down. Call once, at application start.
    pub async fn start_automation(&self) -> CoreResult<AutomationHandle> {
        Ok(aai_workforce::start_automation(self.automation.clone()).await?)
    }

    /// The starter gallery, with what this version can run of each.
    pub fn automation_templates(&self) -> Vec<AutomationTemplateView> {
        templates::all_templates()
            .into_iter()
            .map(|t| AutomationTemplateView {
                trigger: templates::trigger_summary(&t.spec.trigger),
                steps: t
                    .spec
                    .steps
                    .iter()
                    .map(|s| {
                        if s.name.is_empty() {
                            s.id.clone()
                        } else {
                            s.name.clone()
                        }
                    })
                    .collect(),
                availability: templates::availability(&t.spec),
                key: t.key,
                name: t.name,
                description: t.description,
                category: t.category,
            })
            .collect()
    }

    /// Automations, newest definition first, with run counts from stored runs.
    pub async fn automations_list(
        &self,
        company: Option<CompanyId>,
    ) -> CoreResult<Vec<AutomationView>> {
        let filter = WorkflowFilter {
            company,
            ..Default::default()
        };
        let workflows = self.automation.list(&filter).await?;
        let mut names: HashMap<CompanyId, String> = HashMap::new();
        let on_github = self.repos.github.watched().await?;
        let now = aai_core::now();
        let links = self.automation.run_after_links().await?;
        let mut out = Vec::with_capacity(workflows.len());
        for wf in workflows {
            let source = links.get(&wf.id).copied();
            let company_name = match wf.spec.company {
                Some(c) => Some(match names.get(&c) {
                    Some(n) => n.clone(),
                    None => {
                        let n = self.org.get_company(c).await?.name;
                        names.insert(c, n.clone());
                        n
                    }
                }),
                None => None,
            };
            let next_run_at = match (&wf.spec.trigger, wf.spec.enabled) {
                (Trigger::Schedule { schedule }, true) if source.is_none() => {
                    schedule.compile().ok().and_then(|c| c.next_after(now))
                }
                _ => None,
            };
            let mut availability = templates::availability(&wf.spec);
            if github::GitHubEvent::of(&wf.spec.trigger).is_some() && !on_github.contains(&wf.id) {
                availability.trigger_note = Some(
                    "Its GitHub repository is no longer connected, so nothing starts it.".into(),
                );
            }
            out.push(AutomationView {
                stats: self.automation.stats(wf.id).await?,
                trigger: templates::trigger_summary(&wf.spec.trigger),
                availability,
                company_name,
                next_run_at,
                run_options: RunOptions::of(&wf.spec, source),
                run_after: match source {
                    Some(source) => Some(self.run_after_view(source).await?),
                    None => None,
                },
                check: self.check_view(&wf).await?,
                model: self.model_view(&wf).await?,
                can_choose_model: checks::task_for(&wf.spec).is_some(),
                can_check: wf.spec.company.is_some() && checks::assignee(&wf.spec).is_some(),
                workflow: wf,
            });
        }
        Ok(out)
    }

    /// Create an automation from a starter. It starts switched off, so it can
    /// be looked at before it does anything. A schedule is moved to
    /// `timezone` (the owner's IANA zone) when one is given.
    pub async fn automation_create(
        &self,
        actor: &Actor,
        key: &str,
        company: Option<CompanyId>,
        timezone: Option<&str>,
    ) -> CoreResult<Workflow> {
        let template = templates::template(key).ok_or_else(|| CoreError::NotFound {
            entity: "automation template",
            id: key.to_string(),
        })?;
        let availability = templates::availability(&template.spec);
        if !availability.runnable() {
            return Err(CoreError::Conflict(format!(
                "\"{}\" cannot be created: {}",
                template.name,
                unavailable_list(&availability)
            )));
        }
        if availability.needs_company && company.is_none() {
            return Err(CoreError::Invalid(format!(
                "\"{}\" creates work in a company; choose the company it belongs to",
                template.name
            )));
        }
        if let Some(c) = company {
            self.org.get_company(c).await?;
        }
        let mut spec = template.spec;
        templates::localise(&mut spec, timezone).map_err(CoreError::Invalid)?;
        spec.company = company;
        spec.enabled = false;
        let resource = automation_resource(company);
        self.security
            .require_and_record(
                actor,
                automation_action(company),
                &resource,
                json!({ "automation": "create", "template": key }),
            )
            .await?;
        // `import`: saved paused, with a fresh webhook token of its own.
        let outcome = self.automation.import(spec).await.map_err(CoreError::from);
        self.audit_automation_failure(actor, company, "create", &outcome)
            .await;
        outcome
    }

    /// Switch an automation on or off. One with a step this version cannot
    /// perform cannot be switched on.
    pub async fn automation_set_enabled(
        &self,
        actor: &Actor,
        id: WorkflowId,
        enabled: bool,
    ) -> CoreResult<Workflow> {
        let wf = self.automation.get(id).await?;
        if enabled {
            let availability = templates::availability(&wf.spec);
            if !availability.runnable() {
                return Err(CoreError::Conflict(format!(
                    "\"{}\" cannot be switched on: {}",
                    wf.spec.name,
                    unavailable_list(&availability)
                )));
            }
        }
        let company = wf.spec.company;
        self.security
            .require_and_record(
                actor,
                automation_action(company),
                &automation_resource(company),
                json!({ "automation": if enabled { "enable" } else { "disable" }, "workflow_id": id.to_string() }),
            )
            .await?;
        let outcome = self
            .automation
            .set_enabled(id, enabled)
            .await
            .map_err(CoreError::from);
        self.audit_automation_failure(actor, company, "set_enabled", &outcome)
            .await;
        outcome
    }

    /// Set (`Some`) or remove (`None`) the automation's "ask me when one run
    /// would exceed $X" limit. Authorised and audited like switching it on
    /// or off. A run above the limit waits for the owner; nothing here
    /// approves anything.
    pub async fn automation_cost_limit_set(
        &self,
        actor: &Actor,
        id: WorkflowId,
        limit_usd: Option<f64>,
    ) -> CoreResult<Option<f64>> {
        let wf = self.automation.get(id).await?;
        let company = wf.spec.company;
        self.security
            .require_and_record(
                actor,
                automation_action(company),
                &automation_resource(company),
                json!({ "automation": "cost_limit", "workflow_id": id.to_string(), "limit_usd": limit_usd }),
            )
            .await?;
        let outcome = self
            .automation
            .set_cost_limit(id, limit_usd)
            .await
            .map_err(CoreError::from);
        self.audit_automation_failure(actor, company, "cost_limit", &outcome)
            .await;
        outcome
    }

    /// Delete an automation and its definition history. Its past runs stay
    /// in the run history; the tasks and messages it created are not touched.
    pub async fn automation_delete(&self, actor: &Actor, id: WorkflowId) -> CoreResult<()> {
        let wf = self.automation.get(id).await?;
        let company = wf.spec.company;
        self.security
            .require_and_record(
                actor,
                automation_action(company),
                &automation_resource(company),
                json!({ "automation": "delete", "workflow_id": id.to_string(), "name": wf.spec.name }),
            )
            .await?;
        let outcome = match self.automation.delete(id).await {
            Ok(()) => match self.forget_looks(id).await {
                Ok(()) => self.automation_models().clear(id).await,
                Err(e) => Err(e),
            },
            Err(e) => Err(e.into()),
        };
        self.audit_automation_failure(actor, company, "delete", &outcome)
            .await;
        outcome
    }

    /// Run an automation now, whatever its trigger. A switched-off automation
    /// and an engaged emergency stop are reported, not overridden.
    pub async fn automation_run_now(
        &self,
        actor: &Actor,
        id: WorkflowId,
    ) -> CoreResult<RunNowOutcome> {
        let wf = self.automation.get(id).await?;
        let availability = templates::availability(&wf.spec);
        if !availability.runnable() {
            return Err(CoreError::Conflict(format!(
                "\"{}\" cannot run: {}",
                wf.spec.name,
                unavailable_list(&availability)
            )));
        }
        let company = wf.spec.company;
        self.security
            .require_and_record(
                actor,
                automation_action(company),
                &automation_resource(company),
                json!({ "automation": "run_now", "workflow_id": id.to_string() }),
            )
            .await?;
        let by = actor_label(actor);
        let outcome = self
            .automation
            .trigger_manually(id, json!({}), Some(by))
            .await
            .map_err(CoreError::from);
        self.audit_automation_failure(actor, company, "run_now", &outcome)
            .await;
        Ok(match outcome? {
            TriggerOutcome::Started(run) => RunNowOutcome {
                run: Some(*run),
                skipped: None,
            },
            TriggerOutcome::Skipped(reason) => RunNowOutcome {
                run: None,
                skipped: Some(skip_text(&reason)),
            },
        })
    }

    /// Runs, newest first. `limit` is clamped to 1..=200.
    pub async fn automation_runs(
        &self,
        workflow: Option<WorkflowId>,
        limit: u32,
    ) -> CoreResult<Vec<AutomationRunView>> {
        let filter = RunFilter {
            workflow,
            company: None,
            statuses: Vec::new(),
            trigger: None,
            since: None,
            until: None,
            limit: limit.clamp(1, 200),
            offset: 0,
        };
        let runs = self.automation.list_runs(&filter).await?.items;
        let ids: Vec<WorkflowRunId> = runs.iter().map(|r| r.id).collect();
        let mut looks: HashMap<WorkflowRunId, CheckRunView> = self
            .automation
            .pre_checks_of(&ids)
            .await?
            .iter()
            .filter_map(|s| Some((s.run_id, checks::run_view(s)?)))
            .collect();
        let mut names: HashMap<(WorkflowId, u32), String> = HashMap::new();
        let mut out = Vec::with_capacity(runs.len());
        for run in runs {
            let key = (run.workflow_id, run.workflow_version);
            let name = match names.get(&key) {
                Some(n) => n.clone(),
                None => {
                    let n = match self
                        .automation
                        .get_version(run.workflow_id, run.workflow_version)
                        .await
                    {
                        Ok(w) => w.spec.name,
                        // Deleted since: the run record is all that is left.
                        Err(aai_automation::AutomationError::NotFound { .. }) => {
                            "Deleted automation".to_string()
                        }
                        Err(e) => return Err(e.into()),
                    };
                    names.insert(key, n.clone());
                    n
                }
            };
            out.push(AutomationRunView {
                check: looks.remove(&run.id),
                run,
                workflow_name: name,
            });
        }
        Ok(out)
    }

    /// One run with its steps and the definition it ran.
    pub async fn automation_run(&self, id: WorkflowRunId) -> CoreResult<RunDetail> {
        Ok(self.automation.get_run(id).await?)
    }

    /// Steps held for a person's decision, oldest run first.
    pub async fn automation_approvals(&self) -> CoreResult<Vec<PendingApproval>> {
        Ok(self.automation.pending_approvals().await?)
    }

    /// Approve or reject the step a run is held at. Authorised by the step's
    /// risk like a held tool call, and recorded in the audit trail.
    ///
    /// While the emergency stop is engaged an approval is refused, like a held
    /// tool call's: the step stays waiting for the owner, so releasing the
    /// stop does not let a run carry on by a decision taken under it.
    /// Rejecting stays possible.
    pub async fn automation_decide(
        &self,
        actor: &Actor,
        run_id: WorkflowRunId,
        approve: bool,
        note: Option<String>,
    ) -> CoreResult<WorkflowRun> {
        if approve {
            self.ensure_running()?;
        }
        let pending = self
            .automation
            .pending_approvals()
            .await?
            .into_iter()
            .find(|p| p.run.id == run_id)
            .ok_or_else(|| CoreError::Conflict("this run is not waiting for a decision".into()))?;
        let detail = self.automation.get_run(run_id).await?;
        let held = HeldAction {
            kind: "automation_step".into(),
            id: run_id.to_string(),
            company: pending.run.company,
            risk: step_risk(&detail, &pending.step_id),
            // The owner's cost limit is decided by the owner alone.
            requires: if pending.approval.source == aai_automation::ApprovalSource::Cost {
                ApproverRequirement::Owner
            } else {
                ApproverRequirement::ByRisk
            },
            requested_by: None,
            summary: format!("{}: {}", pending.workflow_name, pending.approval.prompt),
        };
        let verdict = if approve {
            Verdict::Approve
        } else {
            Verdict::Deny
        };
        let note = note.map(|n| n.trim().to_string()).filter(|n| !n.is_empty());
        let decision = self
            .security
            .decide_approval(actor, &held, verdict, note.as_deref())
            .await?;
        let by = decision.decided_by();
        let applied = if approve {
            self.automation.approve(run_id, &by, note).await
        } else {
            self.automation.reject(run_id, &by, note).await
        };
        match applied {
            Ok(run) => Ok(run),
            Err(e) => {
                if let Err(audit) = self
                    .security
                    .record_approval_not_applied(decision, &e.to_string())
                    .await
                {
                    tracing::error!(error = %audit, "could not record that an automation decision was not applied");
                }
                Err(e.into())
            }
        }
    }

    /// Cancel a run that has not finished. What it already did stays done.
    pub async fn automation_cancel_run(
        &self,
        actor: &Actor,
        run_id: WorkflowRunId,
    ) -> CoreResult<WorkflowRun> {
        let detail = self.automation.get_run(run_id).await?;
        let company = detail.run.company;
        self.security
            .require_and_record(
                actor,
                automation_action(company),
                &automation_resource(company),
                json!({ "automation": "cancel_run", "run_id": run_id.to_string() }),
            )
            .await?;
        let outcome = self
            .automation
            .cancel_run(run_id, &format!("cancelled by {}", actor_label(actor)))
            .await
            .map_err(CoreError::from);
        self.audit_automation_failure(actor, company, "cancel_run", &outcome)
            .await;
        outcome
    }

    /// Settle a run the app stopped in the middle of an action that must not
    /// run twice: `retry` runs the step again, otherwise the run fails.
    pub async fn automation_resolve(
        &self,
        actor: &Actor,
        run_id: WorkflowRunId,
        retry: bool,
    ) -> CoreResult<WorkflowRun> {
        let detail = self.automation.get_run(run_id).await?;
        if detail.run.status != RunStatus::NeedsVerification {
            return Err(CoreError::Conflict(
                "this run is not waiting for a check".into(),
            ));
        }
        let company = detail.run.company;
        self.security
            .require_and_record(
                actor,
                automation_action(company),
                &automation_resource(company),
                json!({ "automation": "resolve", "run_id": run_id.to_string(), "retry": retry }),
            )
            .await?;
        let decision = if retry {
            VerificationDecision::Retry
        } else {
            VerificationDecision::Fail
        };
        let outcome = self
            .automation
            .resolve_verification(run_id, decision)
            .await
            .map_err(CoreError::from);
        self.audit_automation_failure(actor, company, "resolve", &outcome)
            .await;
        outcome
    }

    async fn audit_automation_failure<T>(
        &self,
        actor: &Actor,
        company: Option<CompanyId>,
        change: &str,
        outcome: &CoreResult<T>,
    ) {
        let Err(e) = outcome else { return };
        let entry = AuditEntry::new(
            actor,
            automation_action(company),
            &automation_resource(company),
            AuditOutcome::Failed,
        )
        .with_reason(e.to_string())
        .with_details(json!({ "automation": change }));
        if let Err(audit) = self.security.audit().record(entry).await {
            tracing::error!(error = %audit, change, "could not record that an automation change was not applied");
        }
    }
}

/// Changing a company's automations is changing the company; one that
/// belongs to no company is an installation setting.
fn automation_action(company: Option<CompanyId>) -> Action {
    match company {
        Some(_) => Action::CompanyUpdate,
        None => Action::SettingsChange,
    }
}

fn automation_resource(company: Option<CompanyId>) -> Resource {
    match company {
        Some(c) => Resource::Company(c),
        None => Resource::App,
    }
}

fn actor_label(actor: &Actor) -> String {
    match actor.human() {
        Some(h) => format!("user:{}", h.user_id()),
        None => actor.kind().as_str().to_string(),
    }
}

/// The risk of the step a run is held at: the action's catalog risk, or
/// medium for an approval step (it gates whatever follows).
fn step_risk(detail: &RunDetail, step_id: &str) -> RiskLevel {
    detail
        .workflow
        .as_ref()
        .and_then(|w| w.spec.steps.iter().find(|s| s.id == step_id))
        .and_then(|s| match &s.kind {
            StepKind::Action { action, .. } => WorkforceActions::catalog().get(&action.kind),
            _ => None,
        })
        .map_or(RiskLevel::Medium, |spec| spec.risk)
}

fn unavailable_list(a: &Availability) -> String {
    a.unavailable
        .iter()
        .map(|u| format!("step \"{}\" ({}): {}", u.step, u.action, u.reason))
        .collect::<Vec<_>>()
        .join("; ")
}

fn skip_text(reason: &aai_automation::SkipReason) -> String {
    use aai_automation::SkipReason as S;
    match reason {
        S::Disabled => "It is switched off. Switch it on to run it.".into(),
        S::EmergencyStop => {
            "The emergency stop is engaged; nothing runs until it is released.".into()
        }
        S::AlreadyRunning => "It is already running and does not start a second run.".into(),
        S::RateLimited { per, limit } => {
            format!("It has reached its limit of {limit} runs per {per}.")
        }
        S::Duplicate => "This occurrence already started a run.".into(),
        S::OwnEvent => "The event came from this automation itself.".into(),
        S::HookLoop { chain } => format!(
            "Starting it would loop or chain too far ({} automations already in the chain).",
            chain.len()
        ),
        S::Held { detail } => format!("It is on hold: {detail}"),
    }
}
