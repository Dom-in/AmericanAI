//! Status history and the time accounting derived from it.
//!
//! One [`StatusHistoryEntry`] is written for every status change that
//! actually happens, cascaded side effects included. Everything about time in
//! this crate is computed from those rows (and the accumulators maintained
//! alongside them on the task): nothing is estimated.

use crate::actor::{Actor, Origin};
use crate::model::FailureCategory;
use crate::status::TaskStatus;
use aai_core::id::{CompanyId, TaskId};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// One recorded status change.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StatusHistoryEntry {
    /// Monotonic sequence number: the total order of changes.
    pub seq: i64,
    pub task: TaskId,
    pub company: CompanyId,
    /// `None` for the entry written when the task was created.
    pub from: Option<TaskStatus>,
    pub to: TaskStatus,
    pub at: DateTime<Utc>,
    /// Who set the change in motion. For a cascaded side effect this is the
    /// actor of the triggering action; `cause` says how it came about.
    pub actor: Actor,
    pub reason: Option<String>,
    /// Machine-readable origin: `created`, `transition`, `claimed`,
    /// `assigned`, `unassigned`, `dependency_change`, `parent_cancelled`,
    /// `readiness_refresh`, `paused`, `resumed`, `board_move`.
    pub cause: String,
    /// Recorded on entries into `Failed`: the failure category at that moment.
    pub failure_category: Option<FailureCategory>,
}

/// A recorded status change together with its [`Origin`]: what set it in
/// motion on the actor's behalf (an automation, the worker, the planner),
/// when the acting handle said so. Serialises as the entry's own fields plus
/// `"origin"` (`null` when none was recorded).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttributedHistoryEntry {
    #[serde(flatten)]
    pub entry: StatusHistoryEntry,
    pub origin: Option<Origin>,
}

/// A status change about to be recorded (the sequence number is assigned by the store).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewHistoryEntry {
    pub task: TaskId,
    pub company: CompanyId,
    pub from: Option<TaskStatus>,
    pub to: TaskStatus,
    pub at: DateTime<Utc>,
    pub actor: Actor,
    pub reason: Option<String>,
    pub cause: &'static str,
    pub failure_category: Option<FailureCategory>,
    /// What set the change in motion on the actor's behalf, if known.
    pub origin: Option<Origin>,
}

/// How long a task has spent in each status, from its recorded history.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TimeInStatus {
    pub task: TaskId,
    /// Seconds per status. Only statuses the task was recorded in appear.
    pub seconds_by_status: BTreeMap<TaskStatus, f64>,
    /// Seconds in work statuses (InProgress + Reviewing + Testing).
    pub active_seconds: f64,
    /// The status of the last recorded entry, and since when.
    pub current: Option<TaskStatus>,
    pub current_since: Option<DateTime<Utc>>,
    /// Whether the history starts at the task's creation. False for tasks
    /// older than the history table: their earlier time is unknown and not included.
    pub complete: bool,
    pub computed_at: DateTime<Utc>,
}

/// Measured working time of a task.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ActualTime {
    pub task: TaskId,
    /// First entry into a work status.
    pub started_at: Option<DateTime<Utc>>,
    pub completed_at: Option<DateTime<Utc>>,
    /// Seconds spent in work statuses so far, the running interval included.
    pub seconds: f64,
    /// Whether the clock is running (the task is in a work status right now).
    pub running: bool,
    pub computed_at: DateTime<Utc>,
}

/// Fold a task's history (oldest first) into time per status. The interval
/// of the last entry runs until `now`, unless that status is terminal.
pub fn time_in_status(
    task: TaskId,
    entries: &[StatusHistoryEntry],
    now: DateTime<Utc>,
) -> TimeInStatus {
    let mut seconds_by_status: BTreeMap<TaskStatus, f64> = BTreeMap::new();
    let mut add = |status: TaskStatus, from: DateTime<Utc>, to: DateTime<Utc>| {
        let micros = (to - from).num_microseconds().unwrap_or(0).max(0);
        *seconds_by_status.entry(status).or_default() += micros as f64 / 1_000_000.0;
    };
    for pair in entries.windows(2) {
        add(pair[0].to, pair[0].at, pair[1].at);
    }
    let last = entries.last();
    if let Some(last) = last {
        if last.to.is_terminal() {
            // A finished task stops accumulating; make the status visible anyway.
            add(last.to, last.at, last.at);
        } else {
            add(last.to, last.at, now);
        }
    }
    let active_seconds = seconds_by_status
        .iter()
        .filter(|(s, _)| s.is_work())
        .map(|(_, v)| *v)
        .sum();
    TimeInStatus {
        task,
        seconds_by_status,
        active_seconds,
        current: last.map(|e| e.to),
        current_since: last.map(|e| e.at),
        complete: entries.first().is_some_and(|e| e.from.is_none()),
        computed_at: now,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use TaskStatus::*;
    use chrono::Duration;

    fn entry(
        seq: i64,
        from: Option<TaskStatus>,
        to: TaskStatus,
        at: DateTime<Utc>,
    ) -> StatusHistoryEntry {
        StatusHistoryEntry {
            seq,
            task: TaskId::new(),
            company: CompanyId::new(),
            from,
            to,
            at,
            actor: Actor::System,
            reason: None,
            cause: "transition".into(),
            failure_category: None,
        }
    }

    #[test]
    fn intervals_are_attributed_to_the_status_they_were_spent_in() {
        let t0 = Utc::now();
        let h = |n: i64| t0 + Duration::hours(n);
        let entries = vec![
            entry(1, None, Backlog, h(0)),
            entry(2, Some(Backlog), Ready, h(1)),
            entry(3, Some(Ready), InProgress, h(3)),
            entry(4, Some(InProgress), Paused, h(5)),
            entry(5, Some(Paused), InProgress, h(8)),
            entry(6, Some(InProgress), Testing, h(9)),
        ];
        let t = time_in_status(TaskId::new(), &entries, h(10));
        assert_eq!(t.seconds_by_status[&Backlog], 3600.0);
        assert_eq!(t.seconds_by_status[&Ready], 7200.0);
        assert_eq!(t.seconds_by_status[&InProgress], 3.0 * 3600.0);
        assert_eq!(t.seconds_by_status[&Paused], 3.0 * 3600.0);
        assert_eq!(t.seconds_by_status[&Testing], 3600.0);
        assert_eq!(t.active_seconds, 4.0 * 3600.0);
        assert_eq!((t.current, t.current_since), (Some(Testing), Some(h(9))));
        assert!(t.complete);
    }

    #[test]
    fn terminal_statuses_stop_the_clock_and_partial_history_is_flagged() {
        let t0 = Utc::now();
        let entries = vec![entry(1, Some(InProgress), Completed, t0)];
        let t = time_in_status(TaskId::new(), &entries, t0 + Duration::days(30));
        assert_eq!(t.seconds_by_status[&Completed], 0.0);
        assert_eq!(t.active_seconds, 0.0);
        assert!(!t.complete);
        let empty = time_in_status(TaskId::new(), &[], t0);
        assert!(empty.seconds_by_status.is_empty() && empty.current.is_none() && !empty.complete);
    }
}
