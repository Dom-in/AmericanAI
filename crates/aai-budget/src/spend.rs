//! Reading spend: recorded usage from `model_usage` and holds from open
//! reservations.
//!
//! `model_usage` is written by `aai-gateway` (one row per request it made).
//! A request belongs to a company through its employee or, failing that, its
//! task, exactly as `aai-analytics` attributes it. Costs that were not
//! recorded stay unknown: they are counted, never filled in.
//!
//! Launches of an external agent CLI count too (`ext_run_usage`, one row per
//! launch, belonging to its run's employee and task), and so do chat answers
//! written by one (`chat_replies` on the `cli` path from the moment the
//! program is started, belonging to the employee and to the company the row
//! names, so it stays in the company's total if the employee is deleted). Their tokens are what the CLI itself reported, unknown when
//! it reported none. Their cost is
//! always unknown: the CLI's own dollar figure is a client-side estimate, not
//! billing data, and is never counted.

use crate::error::{BudgetError, BudgetResult};
use crate::model::{ReservationId, Scope};
use crate::money::usd_to_micros;
use crate::period::Span;
use aai_core::id::TaskId;
use aai_storage::ts;
use chrono::{DateTime, Utc};
use sqlx::sqlite::SqliteRow;
use sqlx::{Row, SqliteConnection};

/// Every recorded use of a model: the gateway's requests and external CLI
/// launches, with the columns the sums read. `company_id` is set where the
/// row itself says which company it is for (a chat answer); elsewhere the
/// company comes from the employee or the task.
macro_rules! all_usage {
    () => {
        "(SELECT at, employee_id, task_id, NULL AS company_id, cost_usd, input_tokens,
                 output_tokens, success
            FROM model_usage
          UNION ALL
          SELECT x.at, ar.employee_id, ar.task_id, NULL, NULL, x.input_tokens, x.output_tokens, 1
            FROM ext_run_usage x JOIN agent_runs ar ON ar.id = x.run_id
          UNION ALL
          SELECT COALESCE(c.ended_at, c.started_at), c.employee_id, NULL, c.company_id, NULL,
                 c.input_tokens, c.output_tokens, 1
            FROM chat_replies c WHERE c.path = 'cli' AND c.agent_id IS NOT NULL)"
    };
}

macro_rules! usage_sums {
    () => {
        "SELECT COALESCE(SUM(u.cost_usd), 0.0) AS cost,
                COALESCE(SUM(u.success = 1 AND u.cost_usd IS NULL), 0) AS unpriced,
                COALESCE(SUM(COALESCE(u.input_tokens, 0) + COALESCE(u.output_tokens, 0)), 0) AS tokens,
                COALESCE(SUM(u.success = 1 AND (u.input_tokens IS NULL OR u.output_tokens IS NULL)), 0) AS untokened"
    };
}

const COMPANY_USAGE: &str = concat!(
    usage_sums!(),
    " FROM ",
    all_usage!(),
    " u
      LEFT JOIN employees e ON e.id = u.employee_id
      LEFT JOIN tasks t ON t.id = u.task_id
      WHERE u.at >= ?1 AND u.at < ?2
        AND COALESCE(u.company_id, e.company_id, t.company_id) = ?3"
);

const EMPLOYEE_USAGE: &str = concat!(
    usage_sums!(),
    " FROM ",
    all_usage!(),
    " u WHERE u.at >= ?1 AND u.at < ?2 AND u.employee_id = ?3"
);

macro_rules! open_reservations {
    () => {
        concat!(
            "SELECT r.est_cost_micros AS est_cost, r.est_tokens AS est_tokens,
                CASE WHEN r.task_id IS NULL THEN 0.0 ELSE (
                    SELECT COALESCE(SUM(u.cost_usd), 0.0) FROM ",
            all_usage!(),
            " u
                    WHERE u.task_id = r.task_id AND u.at >= r.created_at
                      AND (r.employee_id IS NULL OR u.employee_id = r.employee_id)) END AS used_cost,
                CASE WHEN r.task_id IS NULL THEN 0 ELSE (
                    SELECT COALESCE(SUM(COALESCE(u.input_tokens, 0) + COALESCE(u.output_tokens, 0)), 0)
                    FROM ",
            all_usage!(),
            " u
                    WHERE u.task_id = r.task_id AND u.at >= r.created_at
                      AND (r.employee_id IS NULL OR u.employee_id = r.employee_id)) END AS used_tokens
         FROM budget_reservations r
         WHERE r.settled_at IS NULL AND r.expires_at > ?1 AND (?3 IS NULL OR r.id <> ?3)"
        )
    };
}

const COMPANY_HELD: &str = concat!(open_reservations!(), " AND r.company_id = ?2");
const EMPLOYEE_HELD: &str = concat!(open_reservations!(), " AND r.employee_id = ?2");

const TASK_USAGE: &str = concat!(
    usage_sums!(),
    " FROM ",
    all_usage!(),
    " u WHERE u.task_id = ?1"
);

/// Usage recorded in one period for one scope, or by one task.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Recorded {
    pub cost_micros: i64,
    /// Successful requests with no recorded cost.
    pub unpriced: u64,
    pub tokens: i64,
    /// Successful requests with no recorded token count.
    pub untokened: u64,
}

pub(crate) async fn recorded(
    conn: &mut SqliteConnection,
    scope: &Scope,
    span: &Span,
) -> BudgetResult<Recorded> {
    let (sql, key) = match scope.employee {
        Some(e) => (EMPLOYEE_USAGE, e.to_string()),
        None => (COMPANY_USAGE, scope.company.to_string()),
    };
    let row = sqlx::query(sql)
        .bind(ts(span.start))
        .bind(ts(span.end))
        .bind(key)
        .fetch_one(&mut *conn)
        .await?;
    recorded_from_row(&row)
}

/// Everything recorded for one task, whoever worked on it and whenever.
pub(crate) async fn recorded_for_task(
    conn: &mut SqliteConnection,
    task: TaskId,
) -> BudgetResult<Recorded> {
    let row = sqlx::query(TASK_USAGE)
        .bind(task.to_string())
        .fetch_one(&mut *conn)
        .await?;
    recorded_from_row(&row)
}

fn recorded_from_row(row: &SqliteRow) -> BudgetResult<Recorded> {
    let cost: f64 = row.try_get("cost")?;
    Ok(Recorded {
        cost_micros: recorded_micros(cost)?,
        unpriced: count(row.try_get("unpriced")?)?,
        tokens: row.try_get("tokens")?,
        untokened: count(row.try_get("untokened")?)?,
    })
}

/// Budget held by open, unexpired reservations of one scope.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Held {
    pub cost_micros: i64,
    /// Open reservations whose estimate had no price.
    pub unpriced: u64,
    pub tokens: i64,
}

/// A reservation holds its estimate minus what its run has recorded since it
/// was made. Only a reservation with a task can be matched to its usage; one
/// without holds its whole estimate until settled or expired.
pub(crate) async fn held(
    conn: &mut SqliteConnection,
    scope: &Scope,
    now: DateTime<Utc>,
    exclude: Option<ReservationId>,
) -> BudgetResult<Held> {
    let (sql, key) = match scope.employee {
        Some(e) => (EMPLOYEE_HELD, e.to_string()),
        None => (COMPANY_HELD, scope.company.to_string()),
    };
    let rows = sqlx::query(sql)
        .bind(ts(now))
        .bind(key)
        .bind(exclude.map(|r| r.to_string()))
        .fetch_all(&mut *conn)
        .await?;
    let mut held = Held::default();
    for row in rows {
        let est_cost: Option<i64> = row.try_get("est_cost")?;
        let est_tokens: i64 = row.try_get("est_tokens")?;
        let used_cost = recorded_micros(row.try_get("used_cost")?)?;
        let used_tokens: i64 = row.try_get("used_tokens")?;
        match est_cost {
            Some(c) => held.cost_micros = held.cost_micros.saturating_add((c - used_cost).max(0)),
            None => held.unpriced += 1,
        }
        held.tokens = held
            .tokens
            .saturating_add((est_tokens - used_tokens).max(0));
    }
    Ok(held)
}

fn recorded_micros(cost: f64) -> BudgetResult<i64> {
    usd_to_micros(cost)
        .map_err(|e| BudgetError::Corrupt(format!("recorded cost total {cost}: {e}")))
}

fn count(n: i64) -> BudgetResult<u64> {
    u64::try_from(n).map_err(|_| BudgetError::Corrupt(format!("negative request count {n}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn negative_recorded_costs_are_reported_as_corrupt() {
        assert!(matches!(
            recorded_micros(-1.0),
            Err(BudgetError::Corrupt(_))
        ));
        assert_eq!(recorded_micros(0.5).unwrap(), 500_000);
        assert!(matches!(count(-1), Err(BudgetError::Corrupt(_))));
    }
}
