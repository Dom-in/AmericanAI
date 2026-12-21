//! The Schedule calendar: upcoming runs of every scheduled automation and
//! every employee wake timer, with a monthly cost range per schedule.
//!
//! * Automation fire times come from the engine's own schedule code
//!   ([`aai_automation::Schedule::compile`] and `between`), so the calendar
//!   shows exactly what the scheduler will fire, daylight saving included.
//! * A wake timer wakes its employee every `timer_interval_minutes` while the
//!   employee has assigned work and the wake rules admit a run. Its times are
//!   the earliest it can fire, counted from its last timer wake.
//! * The monthly range comes from the automation's newest finished runs
//!   ([`aai_analytics::schedule_cost`]), with the number of runs it is based
//!   on. With no priced history it says so; it is never shown as $0.
//!
//! Only times from now on are listed: what already ran is in the run history.

use crate::AppCore;
use aai_analytics::AnalyticsService;
use aai_analytics::schedule_cost::{self, HISTORY_RUNS, ScheduleEstimate};
use aai_automation::{RunCostEstimate, Trigger, WorkflowFilter, WorkflowId};
use aai_core::id::{CompanyId, EmployeeId};
use aai_core::{CoreError, CoreResult};
use async_trait::async_trait;
use chrono::{DateTime, Duration, Utc};
use serde::Serialize;
use std::collections::HashMap;

/// Most fire times listed per schedule in one range.
pub const OCCURRENCES_PER_SCHEDULE: usize = 1_500;
/// Longest range one call may ask for.
pub const MAX_RANGE_DAYS: i64 = 62;
/// Runs-per-month counting stops here (a run every minute is 43,200).
pub(super) const MONTH_COUNT_CAP: usize = 50_000;

/// What a calendar entry is.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CalendarSource {
    Automation {
        workflow_id: WorkflowId,
    },
    /// Wakes only while the employee has assigned work.
    WakeTimer {
        employee_id: EmployeeId,
        interval_minutes: u32,
    },
}

/// Why a schedule shows "No estimate yet".
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum NoEstimate {
    /// It has not finished a run yet.
    NoPastRuns,
    /// Its past runs made requests whose cost was not recorded.
    NoPricedRuns,
    /// Wake-timer runs are not recorded apart from other runs.
    NotRecorded,
    /// The history could not be read.
    Unreadable,
}

/// One schedule and its fire times in the asked range.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CalendarSchedule {
    pub source: CalendarSource,
    pub name: String,
    pub company_id: Option<CompanyId>,
    pub company_name: Option<String>,
    /// The schedule in words, as on the automation list.
    pub schedule: String,
    pub occurrences: Vec<DateTime<Utc>>,
    /// More fire times fall in the range than [`OCCURRENCES_PER_SCHEDULE`].
    pub truncated: bool,
    pub estimate: Option<ScheduleEstimate>,
    pub no_estimate: Option<NoEstimate>,
    /// The owner's "ask me when one run would exceed" limit, in US dollars.
    pub cost_limit_usd: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ScheduleCalendar {
    pub from: DateTime<Utc>,
    pub to: DateTime<Utc>,
    pub schedules: Vec<CalendarSchedule>,
}

/// Fire times in `(from, to]`, at most [`OCCURRENCES_PER_SCHEDULE`], and
/// whether there were more.
pub fn expand(
    compiled: &aai_automation::schedule::CompiledSchedule,
    from: DateTime<Utc>,
    to: DateTime<Utc>,
) -> (Vec<DateTime<Utc>>, bool) {
    let mut times = compiled.between(from, to, OCCURRENCES_PER_SCHEDULE + 1);
    let truncated = times.len() > OCCURRENCES_PER_SCHEDULE;
    times.truncate(OCCURRENCES_PER_SCHEDULE);
    (times, truncated)
}

/// The fire times the calendar lists for a range that starts at `from`:
/// from now on only, and a time exactly at the start of the range counts.
pub fn upcoming(
    compiled: &aai_automation::schedule::CompiledSchedule,
    now: DateTime<Utc>,
    from: DateTime<Utc>,
    to: DateTime<Utc>,
) -> (Vec<DateTime<Utc>>, bool) {
    // `expand` lists the times after its start: from one instant earlier, a
    // run at the very start of the range (midnight of the first day) counts.
    let start = if from > now {
        from - Duration::nanoseconds(1)
    } else {
        now
    };
    expand(compiled, start, to)
}

/// The earliest times a wake timer can fire in `[from, to]`: one interval
/// after its last wake (or now, when it has not fired since startup), then
/// every interval. Never before `now`.
pub fn wake_times(
    last: Option<DateTime<Utc>>,
    interval_minutes: u32,
    now: DateTime<Utc>,
    from: DateTime<Utc>,
    to: DateTime<Utc>,
) -> (Vec<DateTime<Utc>>, bool) {
    let step = Duration::minutes(i64::from(interval_minutes.max(1)));
    let mut at = last.map_or(now, |l| (l + step).max(now));
    if at < from {
        // Skip whole intervals up to the start of the range.
        let secs = step.num_seconds();
        let behind = ((from - at).num_seconds() + secs - 1) / secs;
        at += step * i32::try_from(behind).unwrap_or(i32::MAX);
    }
    let mut out = Vec::new();
    while at <= to {
        if out.len() == OCCURRENCES_PER_SCHEDULE {
            return (out, true);
        }
        out.push(at);
        at += step;
    }
    (out, false)
}

/// Per-run estimates for the engine's cost limits, from recorded runs.
pub(crate) struct RunCostFromHistory(pub(crate) AnalyticsService);

#[async_trait]
impl RunCostEstimate for RunCostFromHistory {
    async fn per_run_high_usd(&self, workflow: WorkflowId) -> Result<Option<f64>, String> {
        let costs = self
            .0
            .automation_run_costs(workflow.as_uuid(), HISTORY_RUNS)
            .await
            .map_err(|e| e.to_string())?;
        Ok(schedule_cost::estimate(&costs, 1).map(|e| e.per_run_high_usd))
    }
}

impl AppCore {
    /// Every scheduled automation that is switched on and every employee
    /// wake timer that is on, with their fire times in `(from, to]` (from
    /// now on) and a monthly cost range. Reads only.
    pub async fn schedule_calendar(
        &self,
        from: DateTime<Utc>,
        to: DateTime<Utc>,
    ) -> CoreResult<ScheduleCalendar> {
        if to <= from || to - from > Duration::days(MAX_RANGE_DAYS) {
            return Err(CoreError::Invalid(format!(
                "the calendar range must be positive and at most {MAX_RANGE_DAYS} days"
            )));
        }
        let now = aai_core::now();
        let start = from.max(now);
        let mut names: HashMap<CompanyId, String> = HashMap::new();
        let mut schedules = Vec::new();

        let filter = WorkflowFilter {
            enabled: Some(true),
            trigger: Some(aai_automation::TriggerKind::Schedule),
            ..Default::default()
        };
        let analytics = AnalyticsService::new(self.db.clone());
        let links = self.automation.run_after_links().await?;
        for wf in self.automation.list(&filter).await? {
            if links.contains_key(&wf.id) {
                // It runs after another automation; its own schedule rests.
                continue;
            }
            let Trigger::Schedule { schedule } = &wf.spec.trigger else {
                continue;
            };
            let Ok(compiled) = schedule.compile() else {
                tracing::warn!(workflow = %wf.id, "calendar: schedule does not compile; left out");
                continue;
            };
            let (occurrences, truncated) = upcoming(&compiled, now, from, to);
            let per_month = compiled
                .between(now, now + Duration::days(30), MONTH_COUNT_CAP)
                .len() as u64;
            let (estimate, no_estimate) = match analytics
                .automation_run_costs(wf.id.as_uuid(), HISTORY_RUNS)
                .await
            {
                Ok(costs) if costs.is_empty() => (None, Some(NoEstimate::NoPastRuns)),
                Ok(costs) => match schedule_cost::estimate(&costs, per_month) {
                    Some(e) => (Some(e), None),
                    None => (None, Some(NoEstimate::NoPricedRuns)),
                },
                Err(e) => {
                    tracing::warn!(workflow = %wf.id, error = %e, "calendar: run costs unreadable");
                    (None, Some(NoEstimate::Unreadable))
                }
            };
            schedules.push(CalendarSchedule {
                source: CalendarSource::Automation { workflow_id: wf.id },
                company_name: self.company_name(wf.spec.company, &mut names).await?,
                company_id: wf.spec.company,
                schedule: super::templates::trigger_summary(&wf.spec.trigger),
                cost_limit_usd: self.automation.cost_limit(wf.id).await?,
                name: wf.spec.name,
                occurrences,
                truncated,
                estimate,
                no_estimate,
            });
        }

        for company in self.org.list_companies().await? {
            for e in self.org.list_employees(company.id, false).await? {
                let rules = self.org.wake_rules(e.id).await?;
                if !rules.timer_enabled {
                    continue;
                }
                let (occurrences, truncated) = wake_times(
                    self.work.last_timer_wake(e.id),
                    rules.timer_interval_minutes,
                    now,
                    start,
                    to,
                );
                schedules.push(CalendarSchedule {
                    source: CalendarSource::WakeTimer {
                        employee_id: e.id,
                        interval_minutes: rules.timer_interval_minutes,
                    },
                    name: e.name,
                    company_id: Some(company.id),
                    company_name: Some(company.name.clone()),
                    schedule: format!(
                        "Wake timer: every {} minutes while there is assigned work",
                        rules.timer_interval_minutes
                    ),
                    occurrences,
                    truncated,
                    estimate: None,
                    no_estimate: Some(NoEstimate::NotRecorded),
                    cost_limit_usd: None,
                });
            }
        }
        Ok(ScheduleCalendar {
            from,
            to,
            schedules,
        })
    }

    async fn company_name(
        &self,
        company: Option<CompanyId>,
        names: &mut HashMap<CompanyId, String>,
    ) -> CoreResult<Option<String>> {
        let Some(c) = company else {
            return Ok(None);
        };
        if let Some(n) = names.get(&c) {
            return Ok(Some(n.clone()));
        }
        let n = self.org.get_company(c).await?.name;
        names.insert(c, n.clone());
        Ok(Some(n))
    }
}

#[cfg(test)]
#[path = "calendar_tests.rs"]
mod tests;
