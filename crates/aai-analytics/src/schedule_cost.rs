//! What an automation's past runs cost, and the monthly range that follows
//! from it: the data behind the Schedule calendar's cost forecast.
//!
//! A run's cost is the recorded cost of the model requests made for the
//! tasks the run created or worked on (the `task_id` in its step outputs).
//! Only `model_usage` rows count. A run with a successful request whose cost
//! was not recorded has an unknown cost: it is left out of the estimate and
//! counted, never filled in. Requests served by a local model add no cost.

use crate::error::{AnalyticsError, AnalyticsResult};
use serde::{Deserialize, Serialize};
use sqlx::{Row, SqlitePool};
use uuid::Uuid;

/// Finished runs an estimate learns from, newest first.
pub const HISTORY_RUNS: u32 = 10;

/// Recorded cost of one finished automation run.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RunCost {
    pub run_id: String,
    pub finished_at: String,
    /// Sum of the recorded costs, in US dollars.
    pub cost_usd: f64,
    /// Successful requests to a priced model with no recorded cost.
    pub unpriced_requests: u64,
}

impl RunCost {
    /// The recorded cost is the whole cost.
    pub fn complete(&self) -> bool {
        self.unpriced_requests == 0
    }
}

/// An estimated monthly cost range of one schedule, with its basis.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScheduleEstimate {
    /// Past runs with a complete recorded cost the range comes from.
    pub runs: u64,
    /// Past runs left out because a request had no recorded cost.
    pub runs_left_out: u64,
    /// Cheapest and dearest of those runs.
    pub per_run_low_usd: f64,
    pub per_run_high_usd: f64,
    /// Scheduled runs in the next 30 days.
    pub runs_per_month: u64,
    pub monthly_low_usd: f64,
    pub monthly_high_usd: f64,
}

/// The monthly range from past runs: the cheapest to the dearest past run,
/// times the runs scheduled in the next 30 days. `None` ("no estimate yet")
/// when no past run has a complete recorded cost.
pub fn estimate(history: &[RunCost], runs_per_month: u64) -> Option<ScheduleEstimate> {
    let known: Vec<f64> = history
        .iter()
        .filter(|r| r.complete())
        .map(|r| r.cost_usd)
        .collect();
    let low = known.iter().copied().reduce(f64::min)?;
    let high = known.iter().copied().reduce(f64::max)?;
    let n = runs_per_month as f64;
    Some(ScheduleEstimate {
        runs: known.len() as u64,
        runs_left_out: (history.len() - known.len()) as u64,
        per_run_low_usd: low,
        per_run_high_usd: high,
        runs_per_month,
        monthly_low_usd: low * n,
        monthly_high_usd: high * n,
    })
}

/// The newest finished runs of a workflow with what their tasks recorded.
/// A run that created no task, or whose tasks made no request, cost nothing.
const RUN_COSTS: &str = "WITH recent AS (
        SELECT id, finished_at FROM automation_runs
        WHERE workflow_id = ?1 AND finished_at IS NOT NULL
          AND status IN ('succeeded', 'succeeded_silently', 'failed')
        ORDER BY finished_at DESC, id DESC
        LIMIT ?2),
     run_tasks AS (
        SELECT DISTINCT s.run_id, json_extract(s.output, '$.task_id') AS task_id
        FROM automation_step_runs s JOIN recent r ON r.id = s.run_id
        WHERE json_valid(s.output) AND json_type(s.output, '$.task_id') = 'text')
     SELECT r.id AS run_id, r.finished_at AS finished_at,
            COALESCE(SUM(u.cost_usd), 0.0) AS cost,
            COALESCE(SUM(u.success = 1 AND u.cost_usd IS NULL AND NOT EXISTS (
                SELECT 1 FROM models m
                WHERE m.account_id = u.account_id AND m.model_id = u.model_id
                  AND json_valid(m.info) AND json_extract(m.info, '$.pricing.source') = 'local'
                  AND (NOT json_valid(m.overrides) OR json_extract(m.overrides, '$.pricing') IS NULL))), 0) AS unpriced
     FROM recent r
     LEFT JOIN run_tasks rt ON rt.run_id = r.id
     LEFT JOIN model_usage u ON u.task_id = rt.task_id
     GROUP BY r.id, r.finished_at
     ORDER BY r.finished_at DESC, r.id DESC";

pub(crate) async fn run_costs(
    pool: &SqlitePool,
    workflow: Uuid,
    limit: u32,
) -> AnalyticsResult<Vec<RunCost>> {
    let rows = sqlx::query(RUN_COSTS)
        .bind(workflow.to_string())
        .bind(i64::from(limit))
        .fetch_all(pool)
        .await?;
    rows.iter()
        .map(|r| {
            let unpriced: i64 = r.try_get("unpriced")?;
            Ok(RunCost {
                run_id: r.try_get("run_id")?,
                finished_at: r.try_get("finished_at")?,
                cost_usd: r.try_get("cost")?,
                unpriced_requests: u64::try_from(unpriced).map_err(|_| {
                    AnalyticsError::corrupt("model_usage", format!("negative count: {unpriced}"))
                })?,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(cost: f64, unpriced: u64) -> RunCost {
        RunCost {
            run_id: "r".into(),
            finished_at: "2026-12-01T00:00:00Z".into(),
            cost_usd: cost,
            unpriced_requests: unpriced,
        }
    }

    #[test]
    fn no_history_is_no_estimate_never_zero() {
        assert_eq!(estimate(&[], 30), None);
        assert_eq!(
            estimate(&[run(1.0, 2)], 30),
            None,
            "a run with unknown cost is no basis"
        );
    }

    #[test]
    fn the_range_spans_the_cheapest_to_the_dearest_run() {
        let e = estimate(&[run(0.5, 0), run(0.25, 0), run(9.0, 1), run(1.0, 0)], 30).unwrap();
        assert_eq!((e.runs, e.runs_left_out), (3, 1));
        assert_eq!((e.per_run_low_usd, e.per_run_high_usd), (0.25, 1.0));
        assert_eq!((e.monthly_low_usd, e.monthly_high_usd), (7.5, 30.0));
    }

    #[test]
    fn a_schedule_with_no_upcoming_runs_costs_nothing_more() {
        let e = estimate(&[run(2.0, 0)], 0).unwrap();
        assert_eq!((e.monthly_low_usd, e.monthly_high_usd), (0.0, 0.0));
    }
}
