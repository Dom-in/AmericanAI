//! The scheduler: firing schedules and moving runs along.
//!
//! [`AutomationService::tick`] does one complete pass at a given instant and is
//! what tests call, with an injected clock and no sleeping.
//! [`AutomationService::run_loop`] is the production driver: it ticks, sleeps
//! until the next thing is due (or is woken by a new trigger) and listens to
//! the event bus.
//!
//! ## Restarts and missed runs
//!
//! Each schedule has a persisted cursor (`next_fire_at`). Firing a schedule
//! and moving its cursor happen in one transaction, guarded by the cursor's
//! previous value, so an occurrence fires **at most once** even if two ticks
//! race or the process dies between them.
//!
//! When a tick finds a cursor further in the past than
//! `EngineConfig::misfire_grace`, the app was not running (or the emergency
//! stop was engaged) at the scheduled time. The schedule's
//! [`MissedRunPolicy`](crate::schedule::MissedRunPolicy) decides:
//!
//! * `skip` — nothing runs; the cursor moves to the next future occurrence;
//! * `run_once` — exactly one catch-up run starts (its trigger payload has
//!   `catch_up: true` and the count of missed occurrences), then the cursor
//!   moves to the next future occurrence.
//!
//! Either way the backlog is never replayed: being offline for a week does not
//! produce seven "morning research" runs.

use super::AutomationService;
use super::trigger::{SkipReason, TriggerOutcome};
use crate::error::AutomationResult;
use crate::ids::{WorkflowId, WorkflowRunId};
use crate::model::{Trigger, TriggerInfo, TriggerKind};
use crate::schedule::MissedRunPolicy;
use crate::store::{Guard, WorkflowFilter};
use aai_core::id::CompanyId;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;
use tokio::sync::broadcast::error::RecvError;

/// Most occurrences reported per workflow by [`AutomationService::upcoming`].
const UPCOMING_PER_WORKFLOW: usize = 500;
/// Upper bound when counting missed occurrences for the catch-up payload.
const MISSED_COUNT_CAP: usize = 1000;

/// What one tick did.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TickReport {
    /// Schedules, and automations that run after another one, that started a run.
    pub fired: Vec<(WorkflowId, WorkflowRunId)>,
    /// Schedules that were due but did not start a run, and why
    /// (`None`: missed and the policy is `skip`).
    pub not_fired: Vec<(WorkflowId, Option<SkipReason>)>,
    /// Schedules that were due but held (daily model-run cap reached,
    /// pre-check backing off). The occurrence is consumed.
    pub held: Vec<(WorkflowId, String)>,
    /// Runs handed to the engine in this tick.
    pub driven: Vec<WorkflowRunId>,
    /// Problems with individual schedules or runs; the rest of the tick was unaffected.
    pub errors: Vec<String>,
}

/// A scheduled occurrence, for the Schedule calendar.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UpcomingRun {
    pub workflow_id: WorkflowId,
    pub workflow_name: String,
    pub company: Option<CompanyId>,
    pub at: DateTime<Utc>,
}

impl AutomationService {
    /// Fire every schedule that is due at `now`. Runs are queued, not executed.
    async fn fire_schedules(
        &self,
        now: DateTime<Utc>,
        report: &mut TickReport,
    ) -> AutomationResult<()> {
        for (workflow_id, due_at) in self.store().due_schedules(now).await? {
            if let Err(e) = self.fire_one(workflow_id, due_at, now, report).await {
                tracing::error!(workflow = %workflow_id, error = %e, "automation: schedule could not be fired");
                report
                    .errors
                    .push(format!("schedule of workflow {workflow_id}: {e}"));
            }
        }
        Ok(())
    }

    async fn fire_one(
        &self,
        workflow_id: WorkflowId,
        due_at: DateTime<Utc>,
        now: DateTime<Utc>,
        report: &mut TickReport,
    ) -> AutomationResult<()> {
        let Some(wf) = self.store().get_workflow(workflow_id).await? else {
            return Ok(());
        };
        let Trigger::Schedule { schedule } = &wf.spec.trigger else {
            return self.store().delete_schedule(workflow_id).await;
        };
        let compiled = match schedule.compile() {
            Ok(c) => c,
            Err(e) => {
                // A stored schedule that no longer compiles cannot fire; drop
                // the cursor so it is not retried every tick, and say so.
                self.store().delete_schedule(workflow_id).await?;
                return Err(crate::error::AutomationError::Corrupt(format!(
                    "stored schedule is invalid: {e}"
                )));
            }
        };
        let Some(next) = compiled.next_after(now) else {
            return self.store().delete_schedule(workflow_id).await;
        };

        let missed = now - due_at > self.inner.config.misfire_grace;
        if missed && schedule.missed == MissedRunPolicy::Skip {
            self.store()
                .advance_schedule(workflow_id, due_at, next, now)
                .await?;
            report.not_fired.push((workflow_id, None));
            return Ok(());
        }
        if let Some(reason) = self.check_hold(&wf, TriggerKind::Schedule).await? {
            // Consumed like any other skipped occurrence, so it does not
            // re-fire on every tick.
            self.store()
                .advance_schedule(workflow_id, due_at, next, now)
                .await?;
            report.held.push((workflow_id, reason));
            return Ok(());
        }
        // Occurrences that passed without running, the one being caught up included.
        let missed_occurrences = if missed {
            compiled.between(due_at, now, MISSED_COUNT_CAP).len() + 1
        } else {
            0
        };
        let trigger = TriggerInfo {
            kind: TriggerKind::Schedule,
            payload: json!({"scheduled_for": due_at, "fired_at": now, "catch_up": missed, "missed_occurrences": missed_occurrences}),
            event: None,
            actor: None,
        };
        match self
            .admit(
                &wf,
                trigger,
                Guard::Schedule {
                    expected: due_at,
                    next,
                    fired_at: now,
                },
            )
            .await?
        {
            TriggerOutcome::Started(run) => report.fired.push((workflow_id, run.id)),
            // Another tick took this occurrence; its cursor update stands.
            TriggerOutcome::Skipped(SkipReason::Duplicate) => {}
            TriggerOutcome::Skipped(reason) => {
                // Not started (cap, still running, ...): the occurrence is
                // consumed anyway, otherwise it would re-fire on every tick.
                self.store()
                    .advance_schedule(workflow_id, due_at, next, now)
                    .await?;
                report.not_fired.push((workflow_id, Some(reason)));
            }
        }
        Ok(())
    }

    /// One scheduler pass at `now`, without executing anything: fire due
    /// schedules, start the followers of runs that succeeded, and list the
    /// runs that are ready to be driven.
    async fn collect(
        &self,
        now: DateTime<Utc>,
        report: &mut TickReport,
    ) -> AutomationResult<Vec<WorkflowRunId>> {
        if self.stopped() {
            // Emergency stop: nothing fires and nothing advances. Schedules
            // that pass meanwhile are handled by their missed-run policy later.
            return Ok(Vec::new());
        }
        self.fire_schedules(now, report).await?;
        self.fire_followers(now, report).await?;
        Ok(self
            .store()
            .due_runs(now)
            .await?
            .into_iter()
            .filter(|id| !self.is_active(*id))
            .collect())
    }

    /// One complete, deterministic scheduler pass: fire every schedule due at
    /// `now`, then execute every run that is ready, one after another, until
    /// each finishes or has to wait. Returns when all of that is done.
    ///
    /// `now` should be the injected clock's current time. This is the method
    /// tests use; production uses [`Self::run_loop`].
    pub async fn tick(&self, now: DateTime<Utc>) -> AutomationResult<TickReport> {
        let mut report = TickReport::default();
        // Runs finishing can unblock queued ones (`queue` concurrency), so
        // keep going until a pass finds nothing new to drive.
        let mut seen = std::collections::HashSet::new();
        loop {
            let ready: Vec<_> = self
                .collect(now, &mut report)
                .await?
                .into_iter()
                .filter(|id| seen.insert(*id))
                .collect();
            if ready.is_empty() {
                break;
            }
            for id in ready {
                if let Err(e) = self.drive(id).await {
                    tracing::error!(run = %id, error = %e, "automation: run could not be driven");
                    report.errors.push(format!("run {id}: {e}"));
                }
                report.driven.push(id);
            }
        }
        Ok(report)
    }

    /// When the scheduler next has something to do, if anything is pending.
    pub async fn next_due(&self) -> AutomationResult<Option<DateTime<Utc>>> {
        let schedule = self.store().next_schedule_time().await?;
        let wake = self.store().next_wake().await?;
        Ok(match (schedule, wake) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        })
    }

    /// The production driver. Recovers interrupted runs, then loops until
    /// `shutdown` becomes true: fire due schedules, start ready runs (each in
    /// its own task, at most `EngineConfig::max_concurrent_runs` at a time),
    /// feed bus events to [`Self::on_event`], and sleep until the next due
    /// time or until new work arrives.
    ///
    /// Runs that are executing when shutdown is requested are not waited for:
    /// their state is persisted before and after every step, and
    /// [`Self::recover`] settles them at the next start.
    pub async fn run_loop(
        &self,
        mut shutdown: tokio::sync::watch::Receiver<bool>,
    ) -> AutomationResult<()> {
        let mut events = self.inner.bus.subscribe();
        let report = self.recover().await?;
        if !report.needs_verification.is_empty() || !report.failed.is_empty() {
            tracing::warn!(
                needs_verification = report.needs_verification.len(),
                failed = report.failed.len(),
                "automation: interrupted runs need attention"
            );
        }
        let mut last_prune = self.now();

        loop {
            if *shutdown.borrow() {
                return Ok(());
            }
            let now = self.now();
            let mut tick = TickReport::default();
            match self.collect(now, &mut tick).await {
                Ok(ready) => {
                    for id in ready {
                        self.spawn_drive(id);
                    }
                }
                Err(e) => tracing::error!(error = %e, "automation: scheduler pass failed"),
            }
            if now - last_prune > chrono::Duration::hours(6) {
                last_prune = now;
                if let Err(e) = self.prune().await {
                    tracing::warn!(error = %e, "automation: pruning de-duplication records failed");
                }
            }

            let idle = match self.next_due().await {
                Ok(Some(due)) => (due - self.now())
                    .to_std()
                    .unwrap_or(std::time::Duration::ZERO)
                    .min(self.inner.config.max_idle),
                Ok(None) => self.inner.config.max_idle,
                Err(e) => {
                    tracing::error!(error = %e, "automation: could not compute the next due time");
                    self.inner.config.max_idle
                }
            };
            // Never spin: even when something is overdue, yield briefly.
            let idle = idle.max(std::time::Duration::from_millis(50));

            tokio::select! {
                changed = shutdown.changed() => {
                    if changed.is_err() {
                        // The sender is gone: nobody can ask us to stop later, so stop now.
                        return Ok(());
                    }
                }
                _ = self.inner.wake.notified() => {}
                _ = tokio::time::sleep(idle) => {}
                received = events.recv() => match received {
                    Ok(event) => {
                        if let Err(e) = self.on_event(&event).await {
                            tracing::error!(error = %e, "automation: event dispatch failed");
                        }
                    }
                    Err(RecvError::Lagged(missed)) => {
                        tracing::warn!(missed, "automation: fell behind the event bus; replaying from the event log");
                        self.replay_recent_events().await;
                    }
                    Err(RecvError::Closed) => return Ok(()),
                },
            }
        }
    }

    /// After falling behind the bus, re-read the durable log. Event
    /// de-duplication makes re-delivery harmless.
    async fn replay_recent_events(&self) {
        let horizon = self.now() - chrono::Duration::minutes(10);
        match self.inner.db.events().recent(1000).await {
            Ok(mut recent) => {
                recent.reverse();
                for event in recent.iter().filter(|e| e.at >= horizon) {
                    if let Err(e) = self.on_event(event).await {
                        tracing::error!(error = %e, "automation: event dispatch failed during replay");
                    }
                }
            }
            Err(e) => {
                tracing::error!(error = %e, "automation: could not read the event log for replay")
            }
        }
    }

    fn spawn_drive(&self, id: WorkflowRunId) {
        let service = self.clone();
        tokio::spawn(async move {
            let Ok(_permit) = service.inner.permits.clone().acquire_owned().await else {
                return;
            };
            if let Err(e) = service.drive(id).await {
                tracing::error!(run = %id, error = %e, "automation: run could not be driven");
            }
            // A finished run may unblock a queued one.
            service.inner.wake.notify_one();
        });
    }

    /// Scheduled fire times in `(from, to]` across all enabled scheduled
    /// workflows, sorted by time: the data behind a Schedule calendar.
    /// At most 500 occurrences per workflow.
    pub async fn upcoming(
        &self,
        from: DateTime<Utc>,
        to: DateTime<Utc>,
    ) -> AutomationResult<Vec<UpcomingRun>> {
        let mut out = Vec::new();
        let links = self.run_after_links().await?;
        let filter = WorkflowFilter {
            company: None,
            enabled: Some(true),
            trigger: Some(TriggerKind::Schedule),
        };
        for wf in self.store().list_workflows(&filter).await? {
            if links.contains_key(&wf.id) {
                continue;
            }
            let Trigger::Schedule { schedule } = &wf.spec.trigger else {
                continue;
            };
            let Ok(compiled) = schedule.compile() else {
                continue;
            };
            out.extend(
                compiled
                    .between(from, to, UPCOMING_PER_WORKFLOW)
                    .into_iter()
                    .map(|at| UpcomingRun {
                        workflow_id: wf.id,
                        workflow_name: wf.spec.name.clone(),
                        company: wf.spec.company,
                        at,
                    }),
            );
        }
        out.sort_by(|a, b| {
            a.at.cmp(&b.at)
                .then_with(|| a.workflow_id.cmp(&b.workflow_id))
        });
        Ok(out)
    }
}
