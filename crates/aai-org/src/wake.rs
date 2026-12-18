//! Strict wake rules: when an employee may start a run.
//!
//! Idle employees cost nothing, so they only wake for a reason:
//!
//! * work is **assigned** to them, someone **comments** on their task, an
//!   **automation** fires, or the owner asks **on demand**;
//! * a **timer**, only when the owner switched it on for that employee
//!   (off by default);
//! * a **mention** never wakes anyone by itself. The mention is still
//!   delivered to the inbox and read on the next wake for another reason.
//!
//! Duplicate wake requests are merged ([`coalesce_wakes`]): several requests
//! for the same employee and task become one run. Before starting it, the
//! worker asks [`admit`] whether the employee's cooldown and concurrency limit
//! allow a run now. Everything here is pure; the per-employee [`WakeRules`]
//! are stored by [`OrgService::wake_rules`](crate::OrgService::wake_rules).

use crate::error::{OrgError, OrgResult};
use aai_core::id::{EmployeeId, TaskId};
use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// Bounds for [`WakeRules`] fields.
pub const TIMER_INTERVAL_MINUTES: std::ops::RangeInclusive<u32> = 5..=1440;
pub const MAX_COOLDOWN_SECONDS: u32 = 86_400;
pub const MAX_CONCURRENT_RUNS: std::ops::RangeInclusive<u32> = 1..=8;

/// Per-employee wake settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct WakeRules {
    /// Wake on a fixed interval even without new work. Off by default.
    pub timer_enabled: bool,
    /// Interval of the timer wake, when enabled.
    pub timer_interval_minutes: u32,
    /// Minimum pause between the end of one run and the start of the next.
    pub cooldown_seconds: u32,
    /// Runs of this employee that may be in progress at once.
    pub max_concurrent_runs: u32,
}

impl Default for WakeRules {
    fn default() -> Self {
        Self {
            timer_enabled: false,
            timer_interval_minutes: 60,
            cooldown_seconds: 30,
            max_concurrent_runs: 1,
        }
    }
}

impl WakeRules {
    /// Reject out-of-range values with a message naming the field.
    pub fn validate(&self) -> OrgResult<()> {
        if !TIMER_INTERVAL_MINUTES.contains(&self.timer_interval_minutes) {
            return Err(OrgError::Invalid(format!(
                "timer interval must be between {} and {} minutes",
                TIMER_INTERVAL_MINUTES.start(),
                TIMER_INTERVAL_MINUTES.end()
            )));
        }
        if self.cooldown_seconds > MAX_COOLDOWN_SECONDS {
            return Err(OrgError::Invalid(format!(
                "cooldown must be at most {MAX_COOLDOWN_SECONDS} seconds"
            )));
        }
        if !MAX_CONCURRENT_RUNS.contains(&self.max_concurrent_runs) {
            return Err(OrgError::Invalid(format!(
                "max concurrent runs must be between {} and {}",
                MAX_CONCURRENT_RUNS.start(),
                MAX_CONCURRENT_RUNS.end()
            )));
        }
        Ok(())
    }

    /// Whether a request of this kind may wake the employee at all.
    pub fn wakes_on(&self, trigger: WakeTrigger) -> bool {
        match trigger {
            WakeTrigger::Mention => false,
            WakeTrigger::Timer => self.timer_enabled,
            WakeTrigger::Assignment
            | WakeTrigger::Comment
            | WakeTrigger::Automation
            | WakeTrigger::OnDemand => true,
        }
    }
}

/// Why someone asked an employee to wake up.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WakeTrigger {
    Assignment,
    Comment,
    Automation,
    OnDemand,
    Timer,
    /// Never wakes by itself.
    Mention,
}

/// One request to wake an employee, optionally about a task.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WakeRequest {
    pub employee_id: EmployeeId,
    pub task_id: Option<TaskId>,
    pub trigger: WakeTrigger,
    pub requested_at: DateTime<Utc>,
}

/// Several requests for the same employee and task, merged into one wake.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MergedWake {
    pub employee_id: EmployeeId,
    pub task_id: Option<TaskId>,
    /// Distinct triggers, sorted.
    pub triggers: Vec<WakeTrigger>,
    pub first_requested_at: DateTime<Utc>,
    pub last_requested_at: DateTime<Utc>,
    /// How many requests were merged into this wake.
    pub merged: usize,
}

/// A request that wakes no one, and why (so it can be logged, not lost).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NotWoken {
    /// Mentions never wake an employee by themselves.
    MentionOnly,
    /// A timer wake for an employee whose timer is off.
    TimerOff,
}

/// Result of [`coalesce_wakes`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WakeBatch {
    /// One entry per (employee, task), in order of first request.
    pub wakes: Vec<MergedWake>,
    pub ignored: Vec<(WakeRequest, NotWoken)>,
}

/// Merge duplicate wake requests and drop the ones that must not wake anyone.
///
/// Requests for the same employee and the same task (or both without a task)
/// become one [`MergedWake`]. `rules` gives each employee's [`WakeRules`].
pub fn coalesce_wakes(
    requests: impl IntoIterator<Item = WakeRequest>,
    rules: impl Fn(EmployeeId) -> WakeRules,
) -> WakeBatch {
    let mut batch = WakeBatch::default();
    let mut index: HashMap<(EmployeeId, Option<TaskId>), usize> = HashMap::new();
    for req in requests {
        if !rules(req.employee_id).wakes_on(req.trigger) {
            let why = match req.trigger {
                WakeTrigger::Timer => NotWoken::TimerOff,
                _ => NotWoken::MentionOnly,
            };
            batch.ignored.push((req, why));
            continue;
        }
        let key = (req.employee_id, req.task_id);
        match index.get(&key) {
            Some(&i) => {
                let w = &mut batch.wakes[i];
                if !w.triggers.contains(&req.trigger) {
                    w.triggers.push(req.trigger);
                    w.triggers.sort();
                }
                w.first_requested_at = w.first_requested_at.min(req.requested_at);
                w.last_requested_at = w.last_requested_at.max(req.requested_at);
                w.merged += 1;
            }
            None => {
                index.insert(key, batch.wakes.len());
                batch.wakes.push(MergedWake {
                    employee_id: req.employee_id,
                    task_id: req.task_id,
                    triggers: vec![req.trigger],
                    first_requested_at: req.requested_at,
                    last_requested_at: req.requested_at,
                    merged: 1,
                });
            }
        }
    }
    batch
}

/// Whether a run may start now under an employee's [`WakeRules`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "decision", rename_all = "snake_case")]
pub enum Admission {
    Start,
    /// Too soon after the last run; try again at `until`.
    Cooldown {
        until: DateTime<Utc>,
    },
    /// `running` runs already in progress, the limit is `max`.
    AtCapacity {
        running: u32,
        max: u32,
    },
}

/// Decide whether a merged wake may start a run now. `running` counts this
/// employee's runs in progress; `last_run_ended_at` is when the latest run
/// ended (`None` if it never ran).
pub fn admit(
    rules: &WakeRules,
    running: u32,
    last_run_ended_at: Option<DateTime<Utc>>,
    now: DateTime<Utc>,
) -> Admission {
    if running >= rules.max_concurrent_runs {
        return Admission::AtCapacity {
            running,
            max: rules.max_concurrent_runs,
        };
    }
    if let Some(ended) = last_run_ended_at {
        let until = ended + Duration::seconds(i64::from(rules.cooldown_seconds));
        if now < until {
            return Admission::Cooldown { until };
        }
    }
    Admission::Start
}
