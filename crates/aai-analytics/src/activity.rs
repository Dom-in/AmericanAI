//! Activity and reliability: what happened, what went wrong, and how long
//! recovery took - all from recorded events and rows.

use crate::error::AnalyticsResult;
use crate::events::{self, EVENT_LOG_NOTE, Window};
use crate::filter::{Dimension, Filter, Page, Paged};
use crate::measured::{Coverage, Measured};
use crate::range::{Bucket, BucketSpan, TimeRange, TsColumn, seconds_between};
use crate::resources::health::{HealthChange, KIND_HEALTH, health_history};
use crate::sql::{Sql, get_opt_string, get_opt_ts, get_string, get_ts, get_u64};
use crate::stats::Distribution;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;
use std::collections::BTreeMap;

/// Dimensions the event-based queries honour. Events are matched through the
/// `company_id` / `employee_id` in their payload; events that carry neither
/// (account and model-request events, emergency stops) are left out when such
/// a filter is set.
pub const ACTIVITY_DIMENSIONS: [Dimension; 2] = [Dimension::Company, Dimension::Employee];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ActivityPoint {
    pub bucket: BucketSpan,
    /// Only kinds that occurred in the bucket.
    pub by_kind: BTreeMap<String, u64>,
    pub total: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ActivitySeries {
    /// Every bucket of the range, empty ones included.
    pub points: Vec<ActivityPoint>,
    pub totals_by_kind: BTreeMap<String, u64>,
    pub total: Measured<u64>,
}

const PAYLOAD_COMPANY: &str =
    "AND CASE WHEN json_valid(ev.payload) THEN json_extract(ev.payload, '$.company_id') END = ?";
const PAYLOAD_EMPLOYEE: &str =
    "AND CASE WHEN json_valid(ev.payload) THEN json_extract(ev.payload, '$.employee_id') END = ?";

pub(crate) async fn activity_series(
    pool: &SqlitePool,
    filter: &Filter,
    range: &TimeRange,
    bucket: Bucket,
) -> AnalyticsResult<ActivitySeries> {
    let mut sql = Sql::new("SELECT");
    sql.push(bucket.sql_key(TsColumn::EventAt))
        .bind(range.offset.sqlite_modifier());
    sql.push("AS k, ev.kind AS kind, COUNT(*) AS n, MIN(ev.at) AS first_at FROM events ev");
    sql.push_bind("WHERE ev.at >= ?", range.start_text());
    sql.push_bind("AND ev.at < ?", range.end_text());
    if let Some(c) = filter.company {
        sql.push_bind(PAYLOAD_COMPANY, c.to_string());
    }
    if let Some(e) = filter.employee {
        sql.push_bind(PAYLOAD_EMPLOYEE, e.to_string());
    }
    sql.push("GROUP BY k, ev.kind");
    let rows = sql.fetch_all(pool).await?;
    let mut by_bucket: BTreeMap<String, BTreeMap<String, u64>> = BTreeMap::new();
    let mut totals: BTreeMap<String, u64> = BTreeMap::new();
    let mut first: Option<DateTime<Utc>> = None;
    for r in &rows {
        let Some(key) = get_opt_string(r, "k")? else {
            continue;
        };
        let kind = get_string(r, "kind")?;
        let n = get_u64(r, "n")?;
        if let Some(at) = get_opt_ts(r, "first_at", "events")? {
            first = Some(first.map_or(at, |f| f.min(at)));
        }
        *by_bucket
            .entry(key)
            .or_default()
            .entry(kind.clone())
            .or_default() += n;
        *totals.entry(kind).or_default() += n;
    }
    let points = bucket
        .series(range, first)?
        .into_iter()
        .map(|b| {
            let by_kind = by_bucket.remove(&b.key).unwrap_or_default();
            ActivityPoint {
                total: by_kind.values().sum(),
                by_kind,
                bucket: b,
            }
        })
        .collect();
    let total: u64 = totals.values().sum();
    Ok(ActivitySeries {
        points,
        totals_by_kind: totals,
        total: Measured::computed_with(
            total,
            Coverage::complete(total, "recorded events").with_note(EVENT_LOG_NOTE),
        ),
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IncidentKind {
    /// `agent_failed` event: a run ended in failure.
    AgentFailed,
    /// `emergency_stop` event.
    EmergencyStop,
    /// `agent_recovered` event: an interrupted run was found at startup.
    CrashRecovery,
    /// A `tool_executions` row left `uncertain`: started, outcome never confirmed.
    UncertainToolExecution,
    /// A task moved to `failed` (`task_status_history`).
    TaskFailed,
    /// `account_health_changed` event with status `unavailable`.
    AccountUnavailable,
    /// `workflow_failed` event.
    WorkflowFailed,
}

impl IncidentKind {
    pub fn label(self) -> &'static str {
        match self {
            IncidentKind::AgentFailed => "agent run failed",
            IncidentKind::EmergencyStop => "emergency stop",
            IncidentKind::CrashRecovery => "recovery after interruption",
            IncidentKind::UncertainToolExecution => "tool execution with unknown outcome",
            IncidentKind::TaskFailed => "task failed",
            IncidentKind::AccountUnavailable => "account unavailable",
            IncidentKind::WorkflowFailed => "workflow failed",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Incident {
    pub at: DateTime<Utc>,
    pub kind: IncidentKind,
    /// The recorded one-line description.
    pub summary: String,
    /// Recorded reason / error kind / failure category, when there is one.
    pub detail: Option<String>,
    pub company_id: Option<String>,
    pub employee_id: Option<String>,
    pub task_id: Option<String>,
    pub run_id: Option<String>,
    pub account_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct IncidentList {
    /// Newest first.
    pub page: Paged<Incident>,
    /// Counts over the whole range, not just the page.
    pub by_kind: BTreeMap<IncidentKind, u64>,
}

/// Incidents in the range. Emergency stops and account outages are global and
/// are listed whatever the company / employee filter.
pub(crate) async fn incidents(
    pool: &SqlitePool,
    filter: &Filter,
    range: &TimeRange,
    page: Page,
) -> AnalyticsResult<IncidentList> {
    let company = filter.company.map(|c| c.to_string());
    let employee = filter.employee.map(|e| e.to_string());
    let matches = |c: Option<&str>, e: Option<&str>| {
        company.as_deref().is_none_or(|want| c == Some(want))
            && employee.as_deref().is_none_or(|want| e == Some(want))
    };
    let mut all: Vec<Incident> = Vec::new();

    let evs = events::fetch(
        pool,
        &[
            "agent_failed",
            "emergency_stop",
            "agent_recovered",
            "workflow_failed",
            KIND_HEALTH,
        ],
        Window::In(*range),
    )
    .await?;
    for e in &evs {
        let (kind, global) = match e.kind.as_str() {
            "agent_failed" => (IncidentKind::AgentFailed, false),
            "emergency_stop" => (IncidentKind::EmergencyStop, true),
            "agent_recovered" => (IncidentKind::CrashRecovery, false),
            "workflow_failed" => (IncidentKind::WorkflowFailed, false),
            _ => {
                if e.text("/status") != Some("unavailable") {
                    continue;
                }
                (IncidentKind::AccountUnavailable, true)
            }
        };
        let c = e.text("/company_id");
        let emp = e.text("/employee_id");
        if !global && !matches(c, emp) {
            continue;
        }
        let detail = match kind {
            IncidentKind::AccountUnavailable => e.text("/error_kind").map(str::to_string),
            IncidentKind::CrashRecovery => e
                .payload
                .get("uncertain_operations")
                .and_then(serde_json::Value::as_u64)
                .map(|n| format!("{n} operation(s) with unknown outcome")),
            _ => e
                .text("/reason")
                .or_else(|| e.text("/error"))
                .map(str::to_string),
        };
        all.push(Incident {
            at: e.at,
            kind,
            summary: e.summary.clone(),
            detail,
            company_id: c.map(str::to_string),
            employee_id: emp.map(str::to_string),
            task_id: e.text("/task_id").map(str::to_string),
            run_id: e.text("/run_id").map(str::to_string),
            account_id: e.text("/account_id").map(str::to_string),
        });
    }

    let mut sql = Sql::new(
        "SELECT x.started_at, x.tool, x.effect, x.run_id, r.employee_id, r.company_id, r.task_id
         FROM tool_executions x JOIN agent_runs r ON r.id = x.run_id
         WHERE x.status = 'uncertain'",
    );
    sql.push_bind("AND x.started_at >= ?", range.start_text());
    sql.push_bind("AND x.started_at < ?", range.end_text());
    for r in &sql.fetch_all(pool).await? {
        let c = get_opt_string(r, "company_id")?;
        let emp = get_string(r, "employee_id")?;
        if !matches(c.as_deref(), Some(&emp)) {
            continue;
        }
        let tool = get_string(r, "tool")?;
        all.push(Incident {
            at: get_ts(r, "started_at", "tool_executions")?,
            kind: IncidentKind::UncertainToolExecution,
            summary: format!("Tool \"{tool}\" was started and its outcome was never confirmed"),
            detail: Some(format!("effect: {}", get_string(r, "effect")?)),
            company_id: c,
            employee_id: Some(emp),
            task_id: get_opt_string(r, "task_id")?,
            run_id: Some(get_string(r, "run_id")?),
            account_id: None,
        });
    }

    let mut sql = Sql::new(
        "SELECT h.at, h.task_id, h.company_id, h.reason, h.failure_category, t.title, t.assignee_id
         FROM task_status_history h LEFT JOIN tasks t ON t.id = h.task_id
         WHERE h.to_status = 'failed'",
    );
    sql.push_bind("AND h.at >= ?", range.start_text());
    sql.push_bind("AND h.at < ?", range.end_text());
    if let Some(c) = &company {
        sql.push_bind("AND h.company_id = ?", c.clone());
    }
    for r in &sql.fetch_all(pool).await? {
        let c = get_string(r, "company_id")?;
        let emp = get_opt_string(r, "assignee_id")?;
        if !matches(Some(&c), emp.as_deref()) {
            continue;
        }
        let title = get_opt_string(r, "title")?.unwrap_or_else(|| "(deleted task)".to_string());
        let reason = get_opt_string(r, "reason")?;
        let category = get_opt_string(r, "failure_category")?;
        let detail = match (category, reason) {
            (Some(c), Some(r)) => Some(format!("{c}: {r}")),
            (Some(x), None) | (None, Some(x)) => Some(x),
            (None, None) => None,
        };
        all.push(Incident {
            at: get_ts(r, "at", "task_status_history")?,
            kind: IncidentKind::TaskFailed,
            summary: format!("Task \"{title}\" failed"),
            detail,
            company_id: Some(c),
            employee_id: emp,
            task_id: Some(get_string(r, "task_id")?),
            run_id: None,
            account_id: None,
        });
    }

    all.sort_by(|a, b| b.at.cmp(&a.at).then_with(|| a.kind.cmp(&b.kind)));
    let mut by_kind: BTreeMap<IncidentKind, u64> = BTreeMap::new();
    for i in &all {
        *by_kind.entry(i.kind).or_default() += 1;
    }
    let total = all.len() as u64;
    let items = all
        .into_iter()
        .skip(page.offset as usize)
        .take(page.limit as usize)
        .collect();
    Ok(IncidentList {
        page: Paged { items, total, page },
        by_kind,
    })
}

/// A period during which an account was not healthy.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FailureEpisode {
    pub account_id: String,
    /// First change to `degraded` or `unavailable` after a healthy state.
    pub started_at: DateTime<Utc>,
    /// The next change to `healthy`; `None` while the episode is still open.
    pub recovered_at: Option<DateTime<Utc>>,
    /// `unavailable` if the account was ever unavailable in the episode.
    pub worst_status: String,
    /// Error kind recorded when the episode began.
    pub error_kind: Option<String>,
}

/// Split one account's health history (oldest first) into failure episodes.
pub fn failure_episodes(account_id: &str, history: &[HealthChange]) -> Vec<FailureEpisode> {
    let failing = |s: &str| matches!(s, "degraded" | "unavailable");
    let mut out: Vec<FailureEpisode> = Vec::new();
    let mut open: Option<FailureEpisode> = None;
    for c in history {
        match (&mut open, failing(&c.status)) {
            (None, true) => {
                open = Some(FailureEpisode {
                    account_id: account_id.to_string(),
                    started_at: c.at,
                    recovered_at: None,
                    worst_status: c.status.clone(),
                    error_kind: c.error_kind.clone(),
                });
            }
            (Some(ep), true) => {
                if c.status == "unavailable" {
                    ep.worst_status = c.status.clone();
                }
            }
            (Some(_), false) if c.status == "healthy" => {
                if let Some(mut ep) = open.take() {
                    ep.recovered_at = Some(c.at);
                    out.push(ep);
                }
            }
            _ => {}
        }
    }
    out.extend(open);
    out
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RecoveryStats {
    /// Failure episodes that began in the range.
    pub episodes: Measured<u64>,
    /// Of those, the ones still without a recorded recovery.
    pub unrecovered: Measured<u64>,
    /// Seconds from the start of an episode to the next `healthy` change, over
    /// the recovered episodes. `mean` is the mean time to recovery.
    pub time_to_recovery_seconds: Measured<Distribution>,
    /// The episodes themselves, newest first.
    pub list: Vec<FailureEpisode>,
}

pub const RECOVERY_DIMENSIONS: [Dimension; 1] = [Dimension::Account];

pub(crate) async fn recovery(
    pool: &SqlitePool,
    filter: &Filter,
    range: &TimeRange,
    now: DateTime<Utc>,
) -> AnalyticsResult<RecoveryStats> {
    let account = filter.account.map(|a| a.to_string());
    // Recoveries after the range end still close episodes that began in it.
    let history = health_history(pool, now.max(range.end)).await?;
    let mut list: Vec<FailureEpisode> = history
        .iter()
        .filter(|(id, _)| account.as_ref().is_none_or(|a| a == *id))
        .flat_map(|(id, changes)| failure_episodes(id, changes))
        .filter(|ep| range.contains(ep.started_at))
        .collect();
    list.sort_by_key(|ep| std::cmp::Reverse(ep.started_at));
    let total = list.len() as u64;
    let durations: Vec<f64> = list
        .iter()
        .filter_map(|ep| ep.recovered_at.map(|r| seconds_between(ep.started_at, r)))
        .collect();
    let recovered = durations.len() as u64;
    let coverage = Coverage::new(recovered, total, "failure episodes").with_note(EVENT_LOG_NOTE);
    let time_to_recovery_seconds = match Distribution::from_samples(durations) {
        Some(d) => Measured::computed_with(d, coverage),
        None if total == 0 => {
            Measured::unknown_with("no provider failure episode began in this range", coverage)
        }
        None => Measured::unknown_with(
            "none of the failure episodes in this range has a recorded recovery yet",
            coverage,
        ),
    };
    let events_cov = || Coverage::complete(total, "failure episodes").with_note(EVENT_LOG_NOTE);
    Ok(RecoveryStats {
        episodes: Measured::computed_with(total, events_cov()),
        unrecovered: Measured::computed_with(total - recovered, events_cov()),
        time_to_recovery_seconds,
        list,
    })
}

/// What became of the work after a handover report was written.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HandoverOutcome {
    /// The run reached `completed` after this handover, with no further handover.
    ContinuedToCompletion,
    /// The run ended in `failed` after this handover.
    RunFailed,
    /// Another handover followed in the same run before it ended.
    HandedOverAgain,
    /// The run has not finished.
    StillOpen,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HandoverCounts {
    pub total: u64,
    pub continued_to_completion: u64,
    pub run_failed: u64,
    pub handed_over_again: u64,
    pub still_open: u64,
}

impl HandoverCounts {
    fn add(&mut self, o: HandoverOutcome) {
        self.total += 1;
        match o {
            HandoverOutcome::ContinuedToCompletion => self.continued_to_completion += 1,
            HandoverOutcome::RunFailed => self.run_failed += 1,
            HandoverOutcome::HandedOverAgain => self.handed_over_again += 1,
            HandoverOutcome::StillOpen => self.still_open += 1,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HandoverOutcomes {
    pub counts: Measured<HandoverCounts>,
    /// Formula: `continued_to_completion / (continued_to_completion +
    /// run_failed)` over handovers written in the range whose run has ended.
    /// Handovers followed by another handover or whose run is still open are
    /// not decided and are outside the denominator (see coverage).
    pub success_rate: Measured<f64>,
    /// By handover reason type (`usage_limit`, `provider_unavailable`, ...).
    pub by_reason: BTreeMap<String, HandoverCounts>,
}

pub const HANDOVER_DIMENSIONS: [Dimension; 2] = [Dimension::Company, Dimension::Employee];

/// Outcome of a handover written at `at`, given its run. Pure.
pub fn handover_outcome(
    at: DateTime<Utc>,
    next_handover_in_run: Option<DateTime<Utc>>,
    run_status: &str,
    run_finished_at: Option<DateTime<Utc>>,
) -> HandoverOutcome {
    if next_handover_in_run.is_some_and(|n| n > at) {
        return HandoverOutcome::HandedOverAgain;
    }
    match (run_status, run_finished_at) {
        ("completed", Some(f)) if f >= at => HandoverOutcome::ContinuedToCompletion,
        ("failed", _) => HandoverOutcome::RunFailed,
        _ => HandoverOutcome::StillOpen,
    }
}

pub(crate) async fn handover_outcomes(
    pool: &SqlitePool,
    filter: &Filter,
    range: &TimeRange,
) -> AnalyticsResult<HandoverOutcomes> {
    let mut sql = Sql::new(
        "SELECT h.at,
                CASE WHEN json_valid(h.report) THEN json_extract(h.report, '$.reason.type') END AS reason,
                r.status, r.finished_at,
                (SELECT MIN(n.at) FROM handovers n WHERE n.run_id = h.run_id AND n.at > h.at) AS next_at
         FROM handovers h JOIN agent_runs r ON r.id = h.run_id",
    );
    sql.push_bind("WHERE h.at >= ?", range.start_text());
    sql.push_bind("AND h.at < ?", range.end_text());
    if let Some(c) = filter.company {
        sql.push_bind("AND r.company_id = ?", c.to_string());
    }
    if let Some(e) = filter.employee {
        sql.push_bind("AND h.employee_id = ?", e.to_string());
    }
    let rows = sql.fetch_all(pool).await?;
    let mut counts = HandoverCounts::default();
    let mut by_reason: BTreeMap<String, HandoverCounts> = BTreeMap::new();
    for r in &rows {
        let outcome = handover_outcome(
            get_ts(r, "at", "handovers")?,
            get_opt_ts(r, "next_at", "handovers")?,
            &get_string(r, "status")?,
            get_opt_ts(r, "finished_at", "agent_runs")?,
        );
        counts.add(outcome);
        let reason = get_opt_string(r, "reason")?.unwrap_or_else(|| "unrecorded".to_string());
        by_reason.entry(reason).or_default().add(outcome);
    }
    let decided = counts.continued_to_completion + counts.run_failed;
    let coverage = Coverage::new(decided, counts.total, "handovers");
    let success_rate = if counts.total == 0 {
        Measured::unknown_with("no handover was written in this selection", coverage)
    } else if decided == 0 {
        Measured::unknown_with(
            "no run that was handed over in this selection has finished yet",
            coverage,
        )
    } else {
        Measured::computed_with(
            counts.continued_to_completion as f64 / decided as f64,
            coverage,
        )
    };
    let total = counts.total;
    Ok(HandoverOutcomes {
        counts: Measured::computed(counts, total, "handovers"),
        success_rate,
        by_reason,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Duration;

    fn t(h: i64) -> DateTime<Utc> {
        DateTime::<Utc>::UNIX_EPOCH + Duration::days(20_000) + Duration::hours(h)
    }

    fn c(h: i64, status: &str) -> HealthChange {
        HealthChange {
            at: t(h),
            status: status.into(),
            error_kind: Some("rate_limited".into()),
            unavailable_until: None,
        }
    }

    #[test]
    fn episodes_run_from_first_failure_to_next_healthy() {
        let history = [
            c(0, "healthy"),
            c(1, "degraded"),
            c(2, "unavailable"),
            c(3, "degraded"),
            c(5, "healthy"),
            c(6, "healthy"),
            c(8, "unavailable"),
        ];
        let eps = failure_episodes("a", &history);
        assert_eq!(eps.len(), 2);
        assert_eq!((eps[0].started_at, eps[0].recovered_at), (t(1), Some(t(5))));
        assert_eq!(eps[0].worst_status, "unavailable");
        assert_eq!((eps[1].started_at, eps[1].recovered_at), (t(8), None));
        assert!(failure_episodes("a", &[]).is_empty());
    }

    #[test]
    fn handover_outcome_rules() {
        use HandoverOutcome::*;
        assert_eq!(
            handover_outcome(t(1), None, "completed", Some(t(3))),
            ContinuedToCompletion
        );
        assert_eq!(
            handover_outcome(t(1), None, "failed", Some(t(3))),
            RunFailed
        );
        assert_eq!(
            handover_outcome(t(1), Some(t(2)), "completed", Some(t(3))),
            HandedOverAgain
        );
        assert_eq!(handover_outcome(t(1), None, "working", None), StillOpen);
        assert_eq!(handover_outcome(t(1), None, "paused", None), StillOpen);
    }
}
