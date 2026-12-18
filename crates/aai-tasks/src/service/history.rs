//! Status history, measured time and the task timeline.

use super::TaskService;
use crate::actor::Actor;
use crate::error::TaskError;
use crate::history::{
    ActualTime, AttributedHistoryEntry, StatusHistoryEntry, TimeInStatus, time_in_status,
};
use aai_core::id::{EmployeeId, TaskId};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::HashMap;

/// Where a timeline entry was read from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TimelineSource {
    /// This crate's status history.
    StatusHistory,
    /// The durable event log (agent runtime events and everything else that
    /// names the task in its payload).
    EventLog,
}

/// One thing that happened to a task. Always backed by a stored record.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TimelineEntry {
    pub at: DateTime<Utc>,
    /// `task_created` / `status_changed` for history entries; the event's
    /// kind (e.g. `agent_started`, `agent_handover`) for event-log entries.
    pub kind: String,
    pub summary: String,
    /// Who did it, when the record says.
    pub actor: Option<Actor>,
    /// The record itself: the history entry or the event's payload.
    pub payload: serde_json::Value,
    pub source: TimelineSource,
}

/// Event kinds the status history already covers; listing them from the
/// event log as well would show every status change twice.
const COVERED_BY_HISTORY: [&str; 2] = ["task_created", "task_status_changed"];

impl TaskService {
    /// Every recorded status change of a task, oldest first. The first entry
    /// of a task created since history exists has `from = None`.
    pub async fn status_history(&self, task: TaskId) -> Result<Vec<StatusHistoryEntry>, TaskError> {
        self.require_task(task).await?;
        Ok(self.history().for_task(task).await?)
    }

    /// [`Self::status_history`] with each entry's [`crate::Origin`]: what set
    /// the change in motion on the actor's behalf (`automation:<id>`,
    /// `worker`, `planner`), when the acting handle named it.
    pub async fn status_history_with_origin(
        &self,
        task: TaskId,
    ) -> Result<Vec<AttributedHistoryEntry>, TaskError> {
        self.require_task(task).await?;
        Ok(self.history().for_task_with_origin(task).await?)
    }

    /// How long the task has spent in each status, from its history.
    pub async fn time_in_status(&self, task: TaskId) -> Result<TimeInStatus, TaskError> {
        let entries = self.status_history(task).await?;
        Ok(time_in_status(task, &entries, self.now()))
    }

    /// Measured working time: seconds spent in work statuses (InProgress,
    /// Reviewing, Testing) from `started_at` until now, excluding every
    /// interval spent Assigned, Waiting, Blocked, Paused or otherwise not
    /// being worked on.
    pub async fn actual_time(&self, task: TaskId) -> Result<ActualTime, TaskError> {
        let t = self.require_task(task).await?;
        let now = self.now();
        Ok(ActualTime {
            task,
            started_at: t.started_at,
            completed_at: t.completed_at,
            seconds: t.actual_seconds(now),
            running: t.status.is_work() && t.status_changed_at.is_some(),
            computed_at: now,
        })
    }

    /// The most recent `limit` things that happened to a task, in
    /// chronological order, assembled from stored records only:
    ///
    /// * this crate's status history (creation and every status change), and
    /// * rows of the durable `events` table whose payload carries this
    ///   task's id as `task_id` (agent runs starting, switching model,
    ///   handing over, resuming, completing; assignments; edits; links).
    ///
    /// `task_created` and `task_status_changed` events are left out because
    /// the status history is the authoritative record of exactly those.
    /// Nothing is synthesised: if no record exists, no entry appears.
    pub async fn task_timeline(
        &self,
        task: TaskId,
        limit: usize,
    ) -> Result<Vec<TimelineEntry>, TaskError> {
        self.require_task(task).await?;
        if limit == 0 {
            return Ok(Vec::new());
        }
        let mut entries: Vec<TimelineEntry> = self
            .history()
            .for_task_with_origin(task)
            .await?
            .iter()
            .map(|AttributedHistoryEntry { entry: h, origin }| {
                let summary = match (h.from, &h.reason) {
                    (None, _) => format!("Created as {}", h.to),
                    (Some(from), Some(reason)) => format!("{from} -> {}: {reason}", h.to),
                    (Some(from), None) => format!("{from} -> {}", h.to),
                };
                let mut payload = json!(h);
                if let (Some(origin), Some(object)) = (origin, payload.as_object_mut()) {
                    object.insert("origin".to_string(), json!(origin));
                }
                TimelineEntry {
                    at: h.at,
                    kind: if h.from.is_none() {
                        "task_created"
                    } else {
                        "status_changed"
                    }
                    .to_string(),
                    summary: match origin {
                        Some(origin) => format!("{summary} (via {origin})"),
                        None => summary,
                    },
                    actor: Some(h.actor),
                    payload,
                    source: TimelineSource::StatusHistory,
                }
            })
            .collect();
        // Ask for extra rows: some of them are the status events filtered out below.
        let fetch = i64::try_from(limit.saturating_mul(3)).unwrap_or(i64::MAX);
        let logged = self.history().logged_events_for_task(task, fetch).await?;
        // The log is read newest first; restore chronological order so the
        // stable sort below keeps same-instant events in the order they were logged.
        entries.extend(
            logged
                .into_iter()
                .rev()
                .filter(|e| !COVERED_BY_HISTORY.contains(&e.kind.as_str()))
                .map(|e| TimelineEntry {
                    at: e.at,
                    actor: e
                        .payload
                        .get("actor")
                        .and_then(|a| serde_json::from_value(a.clone()).ok()),
                    kind: e.kind,
                    summary: e.summary,
                    payload: e.payload,
                    source: TimelineSource::EventLog,
                }),
        );
        // Stable: history entries stay in sequence order among equal timestamps.
        entries.sort_by_key(|e| e.at);
        let skip = entries.len().saturating_sub(limit);
        let mut entries = entries.split_off(skip);
        // Records name people by id ("assigned to employee <uuid>", older
        // records especially); show their names. The payload keeps the ids.
        let mut names = HashMap::new();
        for e in &mut entries {
            e.summary = self.name_employees(&e.summary, &mut names).await;
        }
        Ok(entries)
    }

    /// `text` with every `employee <uuid>` replaced by that employee's name.
    /// An id whose name cannot be found is left as it is.
    pub(crate) async fn name_employees(
        &self,
        text: &str,
        names: &mut HashMap<EmployeeId, Option<String>>,
    ) -> String {
        const MARK: &str = "employee ";
        const UUID_LEN: usize = 36;
        let mut out = String::with_capacity(text.len());
        let mut rest = text;
        while let Some(at) = rest.find(MARK) {
            let id_start = at + MARK.len();
            let id = rest
                .get(id_start..id_start + UUID_LEN)
                .and_then(|s| s.parse::<EmployeeId>().ok());
            let Some(id) = id else {
                out.push_str(&rest[..id_start]);
                rest = &rest[id_start..];
                continue;
            };
            let name = match names.get(&id) {
                Some(known) => known.clone(),
                None => {
                    let found = self.refs().employee_name(id).await.unwrap_or_else(|e| {
                        tracing::warn!(employee = %id, error = %e, "could not read an employee name for the timeline");
                        None
                    });
                    names.insert(id, found.clone());
                    found
                }
            };
            out.push_str(&rest[..at]);
            match name {
                Some(name) => out.push_str(&name),
                None => out.push_str(&rest[at..id_start + UUID_LEN]),
            }
            rest = &rest[id_start + UUID_LEN..];
        }
        out.push_str(rest);
        out
    }
}
