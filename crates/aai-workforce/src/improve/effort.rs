//! What finished work took: time, tokens and cost of a usual task, shown
//! beside the counts in [`super::best`]. It never decides who is named best.
//!
//! Only recorded figures are used. When one is missing for any of the tasks,
//! it is not known: a sum that leaves something out would read low. The cost
//! is what was recorded for the model calls. A coding app's own estimate is
//! not a bill, so work done through one has no known cost.

use super::store::{ImproveStore, internal};
use aai_core::CoreResult;
use aai_core::id::CompanyId;
use serde::Serialize;
use sqlx::Row;
use std::collections::HashMap;

/// `None`: not known.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize)]
pub struct Effort {
    /// Time the task was being worked on; waiting and review are left out.
    pub seconds: Option<f64>,
    /// Everything read and written.
    pub tokens: Option<u64>,
    pub cost_usd: Option<f64>,
}

/// The middle value, or `None` unless every task has one.
fn usual<T: Copy>(values: impl Iterator<Item = Option<T>>, as_f64: fn(T) -> f64) -> Option<f64> {
    let mut all: Vec<f64> = values.map(|v| v.map(as_f64)).collect::<Option<_>>()?;
    all.sort_by(f64::total_cmp);
    let mid = all.len() / 2;
    match all.len() {
        0 => None,
        n if n % 2 == 1 => Some(all[mid]),
        _ => Some((all[mid - 1] + all[mid]) / 2.0),
    }
}

impl Effort {
    /// Of a usual task among these.
    pub(super) fn usual(tasks: &[Self]) -> Self {
        Self {
            seconds: usual(tasks.iter().map(|t| t.seconds), |s| s),
            tokens: usual(tasks.iter().map(|t| t.tokens), |n| n as f64).map(|n| n.round() as u64),
            cost_usd: usual(tasks.iter().map(|t| t.cost_usd), |c| c),
        }
    }
}

impl ImproveStore {
    /// By task id, for every task of the company that was worked on.
    pub(super) async fn effort(&self, company: CompanyId) -> CoreResult<HashMap<String, Effort>> {
        // Cached input is part of `model_usage.input_tokens`, and apart from it in `ext_run_usage`.
        let rows = sqlx::query(
            "SELECT t.id, t.active_micros, \
                    COALESCE(m.calls, 0) AS calls, m.tokens, COALESCE(m.untold, 0) AS untold, m.cost, COALESCE(m.unpriced, 0) AS unpriced, \
                    COALESCE(x.launches, 0) AS launches, x.tokens AS app_tokens, COALESCE(x.untold, 0) AS app_untold \
             FROM tasks t \
             LEFT JOIN (SELECT u.task_id, COUNT(*) AS calls, SUM(u.input_tokens + u.output_tokens) AS tokens, \
                               SUM(u.input_tokens IS NULL OR u.output_tokens IS NULL) AS untold, \
                               SUM(u.cost_usd) AS cost, SUM(u.cost_usd IS NULL) AS unpriced \
                        FROM model_usage u JOIN tasks w ON w.id = u.task_id AND w.company_id = ?1 \
                        WHERE u.success = 1 GROUP BY u.task_id) m ON m.task_id = t.id \
             LEFT JOIN (SELECT r.task_id, COUNT(*) AS launches, \
                               SUM(e.input_tokens + e.output_tokens + COALESCE(e.cache_read_tokens, 0) + COALESCE(e.cache_write_tokens, 0)) AS tokens, \
                               SUM(e.input_tokens IS NULL OR e.output_tokens IS NULL) AS untold \
                        FROM ext_run_usage e JOIN agent_runs r ON r.id = e.run_id WHERE r.company_id = ?1 \
                        GROUP BY r.task_id) x ON x.task_id = t.id \
             WHERE t.company_id = ?1 AND (m.calls > 0 OR x.launches > 0)",
        )
        .bind(company.to_string())
        .fetch_all(&self.pool)
        .await
        .map_err(internal)?;
        rows.iter()
            .map(|r| {
                let n = |c: &str| r.try_get::<i64, _>(c).map_err(internal);
                let maybe = |c: &str| r.try_get::<Option<i64>, _>(c).map_err(internal);
                let told = n("untold")? == 0 && n("app_untold")? == 0;
                let tokens = maybe("tokens")?.unwrap_or(0) + maybe("app_tokens")?.unwrap_or(0);
                let priced = n("calls")? > 0 && n("unpriced")? == 0 && n("launches")? == 0;
                let cost: Option<f64> = r.try_get("cost").map_err(internal)?;
                let micros = n("active_micros")?;
                Ok((
                    r.try_get("id").map_err(internal)?,
                    Effort {
                        seconds: (micros > 0).then_some(micros as f64 / 1e6),
                        tokens: u64::try_from(tokens).ok().filter(|_| told),
                        cost_usd: cost.filter(|_| priced),
                    },
                ))
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::Effort;

    fn effort(seconds: f64, tokens: u64, cost_usd: Option<f64>) -> Effort {
        Effort {
            seconds: Some(seconds),
            tokens: Some(tokens),
            cost_usd,
        }
    }

    #[test]
    fn the_usual_task_is_the_middle_one_and_a_missing_figure_is_not_filled_in() {
        let tasks = [
            effort(10.0, 100, Some(0.1)),
            effort(900.0, 9_000, Some(0.9)),
            effort(20.0, 200, None),
        ];
        let u = Effort::usual(&tasks);
        assert_eq!(
            (u.seconds, u.tokens, u.cost_usd),
            (Some(20.0), Some(200), None)
        );
        let u = Effort::usual(&tasks[..2]);
        assert_eq!((u.tokens, u.cost_usd), (Some(4_550), Some(0.5)));
        assert_eq!(Effort::usual(&[]), Effort::default());
    }
}
