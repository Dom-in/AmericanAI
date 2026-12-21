//! From trigger to queued run.
//!
//! Every way a run can start (schedule, event, signal, webhook, manual) funnels
//! through [`AutomationService::admit`], which applies, in order: emergency
//! stop, enabled check, rate caps, concurrency policy, and finally the
//! trigger-specific guard (event de-duplication, webhook replay, schedule
//! cursor) inside the same transaction that records the run.
//!
//! ## Loop protection for event triggers
//!
//! A workflow that reacts to events can cause events. Four independent
//! barriers keep that from becoming a loop:
//!
//! 1. the engine's own `Workflow*` events about a workflow never trigger that
//!    same workflow;
//! 2. any event whose payload mentions the id of one of the workflow's own
//!    runs is ignored by that workflow (applications should put
//!    `RunContext::run_id` into the payload of events their actions cause);
//! 3. an event id triggers a given workflow at most once, persisted;
//! 4. the per-workflow rate cap bounds whatever gets past the first three.

use super::AutomationService;
use crate::condition::Condition;
use crate::error::{AutomationError, AutomationResult};
use crate::ids::{WorkflowId, WorkflowRunId};
use crate::model::{
    ConcurrencyPolicy, RunStatus, Trigger, TriggerInfo, TriggerKind, Workflow, WorkflowRun,
};
use crate::store::{Guard, WorkflowFilter};
use aai_core::{Event, EventKind};
use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// Most UUID-looking strings examined in one event payload for loop protection.
const MAX_PAYLOAD_IDS: usize = 64;

/// Why a trigger did not start a run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "reason", rename_all = "snake_case")]
pub enum SkipReason {
    Disabled,
    EmergencyStop,
    /// Concurrency policy `skip_if_running` and a run is still unfinished.
    AlreadyRunning,
    /// A cost guard was reached. `per` is `hour` or `day`.
    RateLimited {
        per: String,
        limit: u32,
    },
    /// This event, webhook delivery or schedule occurrence already started a run.
    Duplicate,
    /// The event was caused by this workflow itself.
    OwnEvent,
    /// An automation-starts-automation chain would loop or grow too long
    /// (`crate::hooks::MAX_HOOK_CHAIN`). `chain` lists the workflow ids so far.
    HookLoop {
        chain: Vec<String>,
    },
    /// A daily model-run cap or the pre-check backoff holds the workflow.
    Held {
        detail: String,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub enum TriggerOutcome {
    /// A run was recorded as `Queued`; the scheduler will execute it.
    Started(Box<WorkflowRun>),
    Skipped(SkipReason),
}

impl TriggerOutcome {
    pub fn run(&self) -> Option<&WorkflowRun> {
        match self {
            TriggerOutcome::Started(run) => Some(run),
            TriggerOutcome::Skipped(_) => None,
        }
    }
}

/// An application-defined happening that has no `EventKind`, routed to event
/// triggers and `wait_for_event` steps by `topic`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Signal {
    /// Unique per occurrence; the de-duplication key. Use the source's own
    /// delivery/occurrence id when it has one.
    pub id: String,
    /// e.g. `github.issue.opened`, `build.failed`, `device.reconnected`.
    pub topic: String,
    pub at: DateTime<Utc>,
    pub summary: String,
    pub payload: Value,
}

impl Signal {
    pub fn new(topic: impl Into<String>, payload: Value) -> Self {
        Self {
            id: uuid::Uuid::now_v7().to_string(),
            topic: topic.into(),
            at: aai_core::now(),
            summary: String::new(),
            payload,
        }
    }

    pub fn with_id(mut self, id: impl Into<String>) -> Self {
        self.id = id.into();
        self
    }
}

/// What one event or signal did.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct EventDispatch {
    /// Runs started by event triggers.
    pub started: Vec<(WorkflowId, WorkflowRunId)>,
    /// Workflows whose trigger matched but which did not start a run.
    pub skipped: Vec<(WorkflowId, SkipReason)>,
    /// Workflows whose trigger matched but was held: a daily model-run cap
    /// is reached or the pre-check is backing off. The reason is also the
    /// workflow's `last_skip_reason` in its health.
    pub held: Vec<(WorkflowId, String)>,
    /// Runs that were waiting for this event and can now continue.
    pub resumed: Vec<WorkflowRunId>,
    /// Workflows or runs that could not be processed; the others were unaffected.
    pub errors: Vec<String>,
}

/// A bus event or a signal in one shape.
#[derive(Debug, Clone)]
pub(crate) struct Incoming {
    pub id: String,
    pub kind: Option<EventKind>,
    pub topic: String,
    pub at: DateTime<Utc>,
    pub summary: String,
    pub payload: Value,
}

impl Incoming {
    pub(crate) fn from_event(e: &Event) -> Self {
        let topic = serde_json::to_value(e.kind)
            .ok()
            .and_then(|v| v.as_str().map(str::to_string))
            .unwrap_or_default();
        Self {
            id: e.id.to_string(),
            kind: Some(e.kind),
            topic,
            at: e.at,
            summary: e.summary.clone(),
            payload: e.payload.clone(),
        }
    }

    pub(crate) fn from_signal(s: &Signal) -> Self {
        Self {
            id: format!("signal:{}:{}", s.topic, s.id),
            kind: None,
            topic: s.topic.clone(),
            at: s.at,
            summary: s.summary.clone(),
            payload: s.payload.clone(),
        }
    }

    pub fn matches(&self, kinds: &[EventKind], topics: &[String]) -> bool {
        self.kind.is_some_and(|k| kinds.contains(&k)) || topics.contains(&self.topic)
    }

    /// The `event` document conditions see.
    pub fn document(&self) -> Value {
        json!({"id": self.id, "kind": self.kind, "topic": self.topic, "at": self.at, "summary": self.summary, "payload": self.payload})
    }

    /// The same without the payload, stored on the run.
    fn header(&self) -> Value {
        json!({"id": self.id, "kind": self.kind, "topic": self.topic, "at": self.at, "summary": self.summary})
    }
}

/// Strings in a JSON document that look like UUIDs (bounded).
fn uuid_strings(value: &Value, out: &mut Vec<String>, depth: usize) {
    if depth > 16 || out.len() >= MAX_PAYLOAD_IDS {
        return;
    }
    match value {
        Value::String(s) if s.len() == 36 && uuid::Uuid::parse_str(s).is_ok() => {
            out.push(s.to_ascii_lowercase())
        }
        Value::Array(items) => items.iter().for_each(|v| uuid_strings(v, out, depth + 1)),
        Value::Object(map) => map.values().for_each(|v| uuid_strings(v, out, depth + 1)),
        _ => {}
    }
}

impl AutomationService {
    /// Decide whether a trigger may start a run and, if so, record it as
    /// `Queued` and announce it. The single entry point for all trigger kinds.
    pub(crate) async fn admit(
        &self,
        wf: &Workflow,
        trigger: TriggerInfo,
        guard: Guard,
    ) -> AutomationResult<TriggerOutcome> {
        if self.stopped() {
            return Ok(TriggerOutcome::Skipped(SkipReason::EmergencyStop));
        }
        if !wf.spec.enabled {
            return Ok(TriggerOutcome::Skipped(SkipReason::Disabled));
        }
        let _admission = self.inner.admission.lock().await;
        let now = self.now();

        let hourly = wf
            .spec
            .max_runs_per_hour
            .or(self.inner.config.default_max_runs_per_hour);
        for (limit, window, per) in [
            (hourly, Duration::hours(1), "hour"),
            (wf.spec.max_runs_per_day, Duration::hours(24), "day"),
        ] {
            if let Some(limit) = limit
                && self.store().count_runs_since(wf.id, now - window).await? >= u64::from(limit)
            {
                tracing::warn!(workflow = %wf.id, per, limit, "automation: run cap reached, trigger dropped");
                return Ok(TriggerOutcome::Skipped(SkipReason::RateLimited {
                    per: per.to_string(),
                    limit,
                }));
            }
        }
        let one_at_a_time = match wf.spec.concurrency {
            ConcurrencyPolicy::SkipIfRunning => true,
            // Until the first run is done, a second look finds the same change
            // again. An event is never dropped for that: it brings its own news.
            ConcurrencyPolicy::Allow => {
                wf.spec.pre_check.is_some() && trigger.kind == TriggerKind::Schedule
            }
            _ => false,
        };
        if one_at_a_time && self.store().count_unfinished(wf.id).await? > 0 {
            return Ok(TriggerOutcome::Skipped(SkipReason::AlreadyRunning));
        }

        let run = WorkflowRun {
            id: WorkflowRunId::new(),
            workflow_id: wf.id,
            workflow_version: wf.version,
            company: wf.spec.company,
            trigger,
            status: RunStatus::Queued,
            current_step: Some(wf.spec.entry.clone()),
            wake_at: None,
            error: None,
            failed_step: None,
            steps_started: 0,
            attempts: 0,
            created_at: now,
            started_at: None,
            finished_at: None,
        };
        if !self.store().create_run(&run, &guard).await? {
            return Ok(TriggerOutcome::Skipped(SkipReason::Duplicate));
        }
        self.emit(
            EventKind::WorkflowTriggered,
            format!(
                "Workflow \"{}\" triggered ({})",
                wf.spec.name,
                trigger_label(run.trigger.kind)
            ),
            json!({
                "workflow_id": wf.id,
                "workflow_name": wf.spec.name,
                "workflow_version": wf.version,
                "workflow_run_id": run.id,
                "company_id": wf.spec.company,
                "trigger_kind": run.trigger.kind,
                "unprompted": run.trigger.kind != TriggerKind::Manual,
            }),
        );
        self.inner.wake.notify_one();
        Ok(TriggerOutcome::Started(Box::new(run)))
    }

    /// Start a run by hand ("Run now"). Works for any trigger type; the
    /// payload is available to the workflow as `trigger.payload`. Disabled
    /// workflows and an engaged emergency stop are reported as `Skipped`.
    pub async fn trigger_manually(
        &self,
        id: WorkflowId,
        payload: Value,
        actor: Option<String>,
    ) -> AutomationResult<TriggerOutcome> {
        let wf = self.get(id).await?;
        self.admit(
            &wf,
            TriggerInfo {
                kind: TriggerKind::Manual,
                payload,
                event: None,
                actor,
            },
            Guard::None,
        )
        .await
    }

    /// Feed an event from the application bus to the engine: starts runs of
    /// matching event-triggered workflows and resumes runs waiting for it.
    /// Safe to call more than once with the same event.
    pub async fn on_event(&self, event: &Event) -> AutomationResult<EventDispatch> {
        self.dispatch(Incoming::from_event(event)).await
    }

    /// Feed an application-defined signal to the engine. Same semantics as
    /// [`Self::on_event`], matched by topic and de-duplicated by `Signal::id`.
    pub async fn on_signal(&self, signal: &Signal) -> AutomationResult<EventDispatch> {
        if signal.id.trim().is_empty() || signal.topic.trim().is_empty() {
            return Err(AutomationError::BadInput(
                "a signal needs an id and a topic".into(),
            ));
        }
        self.dispatch(Incoming::from_signal(signal)).await
    }

    /// Deliver a signal to one workflow only, for a source that watches
    /// something on that workflow's behalf (GitHub automations). Unlike
    /// [`Self::on_signal`] no other workflow sees it, whatever its topics,
    /// and waiting steps are not resumed. Every admission rule applies; a
    /// held trigger comes back as [`SkipReason::Held`].
    pub async fn on_signal_for(
        &self,
        id: WorkflowId,
        signal: &Signal,
    ) -> AutomationResult<TriggerOutcome> {
        if signal.id.trim().is_empty() || signal.topic.trim().is_empty() {
            return Err(AutomationError::BadInput(
                "a signal needs an id and a topic".into(),
            ));
        }
        let wf = self.get(id).await?;
        let incoming = Incoming::from_signal(signal);
        let not_for_it = || {
            AutomationError::BadInput(format!(
                "workflow {id} does not react to \"{}\"",
                signal.topic
            ))
        };
        let filter = match &wf.spec.trigger {
            Trigger::Event {
                kinds,
                topics,
                filter,
            } if incoming.matches(kinds, topics) => filter,
            _ => return Err(not_for_it()),
        };
        let mut payload_ids = Vec::new();
        uuid_strings(&incoming.payload, &mut payload_ids, 0);
        match self
            .start_from_event(&wf, filter, &incoming, &payload_ids)
            .await?
        {
            EventStart::Outcome(outcome) => Ok(outcome),
            EventStart::Held(detail) => Ok(TriggerOutcome::Skipped(SkipReason::Held { detail })),
            EventStart::NotForUs => Err(not_for_it()),
        }
    }

    async fn dispatch(&self, incoming: Incoming) -> AutomationResult<EventDispatch> {
        let mut report = EventDispatch::default();

        let candidates = self
            .store()
            .list_workflows(&WorkflowFilter {
                company: None,
                enabled: Some(true),
                trigger: Some(TriggerKind::Event),
            })
            .await?;
        let mut payload_ids = Vec::new();
        uuid_strings(&incoming.payload, &mut payload_ids, 0);
        let links = self.run_after_links().await?;

        for wf in candidates {
            if links.contains_key(&wf.id) {
                // It runs after another automation instead.
                continue;
            }
            let Trigger::Event {
                kinds,
                topics,
                filter,
            } = &wf.spec.trigger
            else {
                continue;
            };
            if !incoming.matches(kinds, topics) {
                continue;
            }
            match self
                .start_from_event(&wf, filter, &incoming, &payload_ids)
                .await
            {
                Ok(EventStart::Outcome(TriggerOutcome::Started(run))) => {
                    report.started.push((wf.id, run.id))
                }
                Ok(EventStart::Outcome(TriggerOutcome::Skipped(reason))) => {
                    report.skipped.push((wf.id, reason))
                }
                Ok(EventStart::Held(reason)) => report.held.push((wf.id, reason)),
                Ok(EventStart::NotForUs) => {}
                Err(e) => {
                    tracing::error!(workflow = %wf.id, error = %e, "automation: event trigger failed");
                    report.errors.push(format!("workflow {}: {e}", wf.id));
                }
            }
        }

        if !self.stopped() {
            self.resume_waiters(&incoming, &mut report).await?;
        }
        Ok(report)
    }

    /// `NotForUs` when the filter does not hold: the event is simply not for this workflow.
    async fn start_from_event(
        &self,
        wf: &Workflow,
        filter: &Condition,
        incoming: &Incoming,
        payload_ids: &[String],
    ) -> AutomationResult<EventStart> {
        let own_engine_event = matches!(
            incoming.kind,
            Some(
                EventKind::WorkflowTriggered
                    | EventKind::WorkflowCompleted
                    | EventKind::WorkflowFailed
                    | EventKind::WorkflowNeedsApproval
            )
        ) && incoming.payload.get("workflow_id").and_then(Value::as_str)
            == Some(wf.id.to_string().as_str());
        if own_engine_event || self.store().any_run_of(wf.id, payload_ids).await? {
            return Ok(EventStart::Outcome(TriggerOutcome::Skipped(
                SkipReason::OwnEvent,
            )));
        }
        let doc = json!({"event": incoming.document(), "payload": incoming.payload});
        let holds = filter.eval(&doc).map_err(|e| {
            AutomationError::Corrupt(format!("trigger filter of workflow {}: {e}", wf.id))
        })?;
        if !holds {
            return Ok(EventStart::NotForUs);
        }
        if !self.stopped()
            && let Some(reason) = self.check_hold(wf, TriggerKind::Event).await?
        {
            return Ok(EventStart::Held(reason));
        }
        let trigger = TriggerInfo {
            kind: TriggerKind::Event,
            payload: incoming.payload.clone(),
            event: Some(incoming.header()),
            actor: None,
        };
        self.admit(
            wf,
            trigger,
            Guard::Event {
                event_id: incoming.id.clone(),
            },
        )
        .await
        .map(EventStart::Outcome)
    }
}

/// What one event did for one event-triggered workflow.
enum EventStart {
    NotForUs,
    Held(String),
    Outcome(TriggerOutcome),
}

fn trigger_label(kind: TriggerKind) -> &'static str {
    match kind {
        TriggerKind::Schedule => "schedule",
        TriggerKind::Event => "event",
        TriggerKind::Webhook => "webhook",
        TriggerKind::Manual => "manual",
    }
}

#[cfg(test)]
#[path = "trigger_tests.rs"]
mod tests;
