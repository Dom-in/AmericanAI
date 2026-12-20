//! What stands between a trigger and model work, and the health bookkeeping
//! when a run ends.
//!
//! * **Holds** ([`AutomationService::check_hold`]): before an unprompted
//!   trigger is admitted, a pre-check that is backing off or a daily model-run
//!   cap that is already reached holds it. Nothing is queued; the reason is
//!   recorded as the automation's last skip and reported to the caller
//!   (`TickReport::held`, `EventDispatch::held`, `WebhookResult::Held`).
//! * **The gate** ([`AutomationService::gate`]): when an admitted run is about
//!   to execute its first step, its pre-check runs (unprompted runs only),
//!   then the run is counted against the daily caps, inside one
//!   `BEGIN IMMEDIATE` transaction. A run refused by a cap ends `Cancelled`
//!   with the reason.
//! * **Outcome** ([`AutomationService::record_outcome`]): a finished run
//!   updates the failure streak and incidents, and a successful one commits
//!   its pre-check cursor.

use super::{AutomationService, RunClaim};
use crate::error::AutomationResult;
use crate::gate_store::{CapScope, ClaimFor, ClaimLimits, ModelClaim};
use crate::health::CheckOutcome;
use crate::model::{RunStatus, StepKind, StepRun, StepStatus, TriggerKind, Workflow, WorkflowRun};
use crate::precheck::{self, CheckOutput, PRE_CHECK_STEP, PreCheck, ProbeContext};
use aai_core::id::CompanyId;
use chrono::{DateTime, NaiveDate, TimeZone, Utc};
use serde_json::{Value, json};

/// Whether the drive loop may go on to the workflow's steps.
pub(crate) enum Gate {
    Proceed,
    Stopped,
}

fn cap_reason(scope: CapScope, used: u32, limit: u32, resets_at: DateTime<Utc>) -> String {
    let whose = match scope {
        CapScope::Automation => "this automation",
        CapScope::Company => "its company",
    };
    format!(
        "the daily limit of {limit} model runs for {whose} is reached ({used} today); unattended runs resume at {}",
        resets_at.to_rfc3339()
    )
}

impl AutomationService {
    /// Start of the counting day containing `now` and start of the next one,
    /// in `EngineConfig::day_zone`.
    pub(crate) fn day_window(&self, now: DateTime<Utc>) -> (DateTime<Utc>, DateTime<Utc>) {
        let tz = self.inner.config.day_zone;
        let today = now.with_timezone(&tz).date_naive();
        let start_of = |date: NaiveDate| {
            // Midnight can fall in a daylight-saving gap; take the first
            // instant of the day that exists.
            (0..24)
                .filter_map(|h| date.and_hms_opt(h, 0, 0))
                .find_map(|t| tz.from_local_datetime(&t).earliest())
                .map(|t| t.with_timezone(&Utc))
        };
        let start = start_of(today).unwrap_or(now);
        let next = today
            .succ_opt()
            .and_then(start_of)
            .unwrap_or(start + chrono::Duration::days(1));
        (start, next)
    }

    /// Whether a run of this definition counts as a model run: it has an
    /// action the catalog does not declare model-free.
    pub(crate) fn uses_model(&self, wf: &Workflow) -> bool {
        wf.spec.steps.iter().any(|s| match &s.kind {
            StepKind::Action { action, .. } => self.inner.catalog.uses_model(&action.kind),
            _ => false,
        })
    }

    pub(crate) fn automation_cap(&self, wf: &Workflow) -> Option<u32> {
        wf.spec
            .max_model_runs_per_day
            .or(self.inner.config.default_max_model_runs_per_day)
    }

    /// The company's cap, its own setting or the engine default.
    pub(crate) async fn company_cap_of(&self, company: CompanyId) -> AutomationResult<Option<u32>> {
        Ok(self
            .inner
            .gates
            .company_cap(company)
            .await?
            .unwrap_or(self.inner.config.default_company_max_model_runs_per_day))
    }

    /// Why an unprompted trigger must not start a run now, if it must not.
    async fn hold_reason(
        &self,
        wf: &Workflow,
        kind: TriggerKind,
    ) -> AutomationResult<Option<String>> {
        if kind == TriggerKind::Manual {
            return Ok(None);
        }
        let now = self.now();
        if wf.spec.pre_check.is_some()
            && let Some(check) = self.inner.gates.check_state(wf.id).await?.health
            && check.consecutive_failures > 0
            && let Some(until) = check.backoff_until.filter(|u| *u > now)
        {
            return Ok(Some(format!(
                "the pre-check failed {} time(s) in a row; it is not tried again before {}",
                check.consecutive_failures,
                until.to_rfc3339()
            )));
        }
        if !self.uses_model(wf) {
            return Ok(None);
        }
        let (since, resets_at) = self.day_window(now);
        if let Some(limit) = self.automation_cap(wf) {
            let used = self
                .inner
                .gates
                .model_runs_of_workflow(wf.id, since)
                .await?;
            if used >= limit {
                return Ok(Some(cap_reason(
                    CapScope::Automation,
                    used,
                    limit,
                    resets_at,
                )));
            }
        }
        if let Some(company) = wf.spec.company
            && let Some(limit) = self.company_cap_of(company).await?
        {
            let used = self
                .inner
                .gates
                .model_runs_of_company(company, since)
                .await?;
            if used >= limit {
                return Ok(Some(cap_reason(CapScope::Company, used, limit, resets_at)));
            }
        }
        Ok(None)
    }

    /// Hold an unprompted trigger when it must not start a run now. Records
    /// the reason as the automation's last skip and returns it.
    pub(crate) async fn check_hold(
        &self,
        wf: &Workflow,
        kind: TriggerKind,
    ) -> AutomationResult<Option<String>> {
        let Some(reason) = self.hold_reason(wf, kind).await? else {
            return Ok(None);
        };
        tracing::info!(workflow = %wf.id, %reason, "automation: trigger held");
        self.inner
            .health
            .record_skip(wf.id, &reason, self.now())
            .await?;
        Ok(Some(reason))
    }

    /// Run the pre-check and count the model run, once, before the first
    /// step of a run. Later calls for the same run find the work done.
    pub(crate) async fn gate(
        &self,
        wf: &Workflow,
        run: &mut WorkflowRun,
        claim: &RunClaim,
    ) -> AutomationResult<Gate> {
        let unprompted = run.trigger.kind != TriggerKind::Manual;
        let check = wf.spec.pre_check.as_ref().filter(|_| unprompted);
        let existing = match check {
            Some(_) if run.steps_started <= 1 => {
                self.store().get_step(run.id, PRE_CHECK_STEP).await?
            }
            _ => None,
        };
        let at_start = run.steps_started == 0 || (run.steps_started == 1 && existing.is_some());
        if !at_start {
            return Ok(Gate::Proceed);
        }
        if let Some(check) = check
            && !existing
                .as_ref()
                .is_some_and(|r| r.status == StepStatus::Succeeded)
            && let Gate::Stopped = self.run_pre_check(wf, run, check, existing, claim).await?
        {
            return Ok(Gate::Stopped);
        }
        if !self.uses_model(wf) {
            return Ok(Gate::Proceed);
        }
        match self.claim_model_use(wf, run, ClaimFor::Run).await? {
            None => Ok(Gate::Proceed),
            Some(reason) => {
                self.finish(wf, run, None, RunStatus::Cancelled, Some(reason))
                    .await?;
                Ok(Gate::Stopped)
            }
        }
    }

    /// Count a run, or an automatic retry of a model step, against the daily
    /// caps. `Some`: a cap refuses it, with the reason (also recorded as the
    /// automation's last skip). Runs a person started are counted, never refused.
    pub(super) async fn claim_model_use(
        &self,
        wf: &Workflow,
        run: &WorkflowRun,
        what: ClaimFor<'_>,
    ) -> AutomationResult<Option<String>> {
        let now = self.now();
        let (since, resets_at) = self.day_window(now);
        let company = match wf.spec.company {
            Some(c) => Some((c, self.company_cap_of(c).await?)),
            None => None,
        };
        let limits = ClaimLimits {
            automation: self.automation_cap(wf),
            company,
            since,
            enforce: run.trigger.kind != TriggerKind::Manual,
        };
        match self
            .inner
            .gates
            .claim_model_run(run.id, what, wf.id, &limits, now)
            .await?
        {
            ModelClaim::Granted | ModelClaim::AlreadyGranted => Ok(None),
            ModelClaim::Denied { scope, used, limit } => {
                let reason = cap_reason(scope, used, limit, resets_at);
                tracing::info!(workflow = %wf.id, run = %run.id, ?what, %reason, "automation: refused by a daily cap");
                self.inner.health.record_skip(wf.id, &reason, now).await?;
                Ok(Some(reason))
            }
        }
    }

    async fn run_pre_check(
        &self,
        wf: &Workflow,
        run: &mut WorkflowRun,
        check: &PreCheck,
        existing: Option<StepRun>,
        claim: &RunClaim,
    ) -> AutomationResult<Gate> {
        let now = self.now();
        let mut record =
            existing.unwrap_or_else(|| super::engine::new_step(run, PRE_CHECK_STEP, now));
        record.attempts += 1;
        record.status = StepStatus::Running;
        record.input = Some(json!({"check": check, "label": check.label()}));
        record.error = None;
        // BEFORE: the check is on record before it runs.
        if !self.store().save_run_and_step(run, &record).await? {
            return Ok(Gate::Stopped);
        }
        let state = self.inner.gates.check_state(wf.id).await?;
        let ctx = ProbeContext {
            run_id: run.id,
            workflow_id: wf.id,
            workflow_name: wf.spec.name.clone(),
            company: wf.spec.company,
            trigger: run.trigger.clone(),
        };
        let probe = self.inner.probe.clone();
        let owned = check.clone();
        // A separate task, so a panicking probe fails the check instead of
        // the engine, and timeout and cancellation can drop it.
        let mut task = tokio::spawn(async move {
            precheck::evaluate(&owned, state.cursor.as_ref(), probe.as_ref(), &ctx, now).await
        });
        let limit = self.inner.config.pre_check_timeout;
        let result: Result<CheckOutput, String> = tokio::select! {
            joined = tokio::time::timeout(limit, &mut task) => match joined {
                Ok(Ok(result)) => result,
                Ok(Err(e)) => Err(if e.is_panic() { "the pre-check panicked" } else { "the pre-check was aborted" }.to_string()),
                Err(_) => {
                    task.abort();
                    Err(format!("the pre-check timed out after {} s", limit.as_secs_f64()))
                }
            },
            _ = claim.cancel.notified() => {
                task.abort();
                record.status = StepStatus::Failed;
                record.error = Some("cancelled while checking".to_string());
                record.finished_at = Some(self.now());
                self.store().save_step(&record).await?;
                return Ok(Gate::Stopped);
            }
        };

        // AFTER: record the outcome and move on, end quietly or fail.
        let now = self.now();
        record.finished_at = Some(now);
        match result {
            Ok(output) => {
                let outcome = if output.found {
                    CheckOutcome::Found
                } else {
                    CheckOutcome::NothingNew
                };
                self.inner.gates.check_ok(wf.id, outcome, now).await?;
                let found = output.found;
                record.output = Some(serde_json::to_value(&output)?);
                record.status = StepStatus::Succeeded;
                if found {
                    if !self.store().save_run_and_step(run, &record).await? {
                        return Ok(Gate::Stopped);
                    }
                    return Ok(Gate::Proceed);
                }
                self.finish(wf, run, Some(&record), RunStatus::SucceededSilently, None)
                    .await?;
                Ok(Gate::Stopped)
            }
            Err(message) => {
                let config = &self.inner.config;
                let (failures, until) = self
                    .inner
                    .gates
                    .check_failed(wf.id, &message, now, |n| {
                        precheck::backoff(
                            n,
                            config.pre_check_backoff_initial,
                            config.pre_check_backoff_max,
                        )
                    })
                    .await?;
                tracing::warn!(workflow = %wf.id, run = %run.id, failures, until = %until, error = %message, "automation: pre-check failed");
                let message = format!("pre-check failed: {message}");
                record.status = StepStatus::Failed;
                record.error = Some(message.clone());
                run.current_step = Some(PRE_CHECK_STEP.to_string());
                self.finish(wf, run, Some(&record), RunStatus::Failed, Some(message))
                    .await?;
                Ok(Gate::Stopped)
            }
        }
    }

    /// Health bookkeeping for a run that just reached a terminal status.
    /// Returns fields for the finish event (failures only).
    pub(crate) async fn record_outcome(
        &self,
        wf: &Workflow,
        run: &WorkflowRun,
    ) -> AutomationResult<Option<Value>> {
        let now = self.now();
        match run.status {
            RunStatus::Succeeded | RunStatus::SucceededSilently => {
                self.inner.health.record_success(wf.id, now).await?;
                if wf.spec.pre_check.is_some()
                    && run.trigger.kind != TriggerKind::Manual
                    && let Some(record) = self.store().get_step(run.id, PRE_CHECK_STEP).await?
                    && let Some(output) = record.output
                {
                    let output: CheckOutput = serde_json::from_value(output)?;
                    if let Some(cursor) = &output.cursor {
                        self.inner
                            .gates
                            .commit_cursor(wf.id, cursor, output.checked_at, now)
                            .await?;
                    }
                }
                Ok(None)
            }
            RunStatus::Failed => {
                let record = self
                    .inner
                    .health
                    .record_failure(
                        wf.id,
                        run.id,
                        run.failed_step.as_deref(),
                        run.error.as_deref().unwrap_or("unknown error"),
                        now,
                    )
                    .await?;
                Ok(Some(json!({
                    "failure_streak": record.failure_streak,
                    "incident_id": record.incident_id,
                    "incident_new": record.incident_new,
                    "incident_acknowledged": record.incident_acknowledged,
                    "needs_attention": record.failure_streak >= self.inner.config.attention_after_failures,
                })))
            }
            _ => Ok(None),
        }
    }
}
