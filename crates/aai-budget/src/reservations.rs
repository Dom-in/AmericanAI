//! Rows of `budget_reservations`: budget held for a run in progress.

use crate::error::{BudgetError, BudgetResult};
use crate::model::{Origin, ReservationId, Scope};
use crate::money::Estimate;
use crate::store::{parse_id, parse_opt_employee};
use aai_core::id::TaskId;
use aai_storage::{parse_ts, ts};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::sqlite::SqliteRow;
use sqlx::{Row, SqliteConnection};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reservation {
    pub id: ReservationId,
    pub scope: Scope,
    /// With a task, the hold shrinks as the run's usage is recorded.
    pub task: Option<TaskId>,
    pub origin: Origin,
    pub estimate: Estimate,
    pub created_at: DateTime<Utc>,
    /// After this an unsettled reservation stops holding budget, so a crashed
    /// run cannot hold it for ever.
    pub expires_at: DateTime<Utc>,
    pub settled_at: Option<DateTime<Utc>>,
    /// The run's real figures, as reported when it was settled.
    pub actual: Option<Estimate>,
}

/// The result of settling a reservation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Settlement {
    pub reservation: Reservation,
    /// The run cost more (money or tokens) than it reserved.
    pub overran: bool,
}

pub(crate) struct NewReservation {
    pub scope: Scope,
    pub task: Option<TaskId>,
    pub origin: Origin,
    pub estimate: Estimate,
    pub now: DateTime<Utc>,
    pub expires_at: DateTime<Utc>,
}

pub(crate) async fn insert(
    conn: &mut SqliteConnection,
    r: &NewReservation,
) -> BudgetResult<ReservationId> {
    let id = ReservationId::new();
    sqlx::query(
        "INSERT INTO budget_reservations (id, company_id, employee_id, task_id, origin, est_cost_micros,
            est_tokens, created_at, expires_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(id.to_string())
    .bind(r.scope.company.to_string())
    .bind(r.scope.employee.map(|e| e.to_string()))
    .bind(r.task.map(|t| t.to_string()))
    .bind(r.origin.as_str())
    .bind(r.estimate.cost_micros)
    .bind(r.estimate.tokens_i64()?)
    .bind(ts(r.now))
    .bind(ts(r.expires_at))
    .execute(&mut *conn)
    .await?;
    Ok(id)
}

pub(crate) async fn get(
    conn: &mut SqliteConnection,
    id: ReservationId,
) -> BudgetResult<Reservation> {
    let row = sqlx::query(
        "SELECT id, company_id, employee_id, task_id, origin, est_cost_micros, est_tokens, created_at,
                expires_at, settled_at, actual_cost_micros, actual_tokens
         FROM budget_reservations WHERE id = ?",
    )
    .bind(id.to_string())
    .fetch_optional(&mut *conn)
    .await?
    .ok_or_else(|| BudgetError::not_found("budget reservation", id))?;
    from_row(&row)
}

/// Close an open reservation with the run's real figures.
pub(crate) async fn settle(
    conn: &mut SqliteConnection,
    id: ReservationId,
    actual: &Estimate,
    now: DateTime<Utc>,
) -> BudgetResult<()> {
    let n = sqlx::query(
        "UPDATE budget_reservations SET settled_at = ?, actual_cost_micros = ?, actual_tokens = ?
         WHERE id = ? AND settled_at IS NULL",
    )
    .bind(ts(now))
    .bind(actual.cost_micros)
    .bind(actual.tokens_i64()?)
    .bind(id.to_string())
    .execute(&mut *conn)
    .await?
    .rows_affected();
    if n != 1 {
        return Err(BudgetError::Conflict(format!(
            "budget reservation {id} is already settled"
        )));
    }
    Ok(())
}

fn from_row(r: &SqliteRow) -> BudgetResult<Reservation> {
    let id: String = r.try_get("id")?;
    let tokens = |col: &str| -> BudgetResult<Option<u64>> {
        let v: Option<i64> = r.try_get(col)?;
        v.map(|n| {
            u64::try_from(n)
                .map_err(|_| BudgetError::Corrupt(format!("reservation {id}: negative {col}")))
        })
        .transpose()
    };
    let settled_at: Option<String> = r.try_get("settled_at")?;
    let task: Option<String> = r.try_get("task_id")?;
    let actual_tokens = tokens("actual_tokens")?;
    let actual = match (settled_at.is_some(), actual_tokens) {
        (true, Some(t)) => Some(Estimate {
            cost_micros: r.try_get("actual_cost_micros")?,
            tokens: t,
        }),
        (true, None) => {
            return Err(BudgetError::Corrupt(format!(
                "reservation {id} is settled without actual figures"
            )));
        }
        (false, _) => None,
    };
    Ok(Reservation {
        id: parse_id("reservation id", &id)?,
        scope: Scope {
            company: parse_id("company id", &r.try_get::<String, _>("company_id")?)?,
            employee: parse_opt_employee(r.try_get("employee_id")?)?,
        },
        task: task
            .as_deref()
            .map(|t| parse_id("task id", t))
            .transpose()?,
        origin: Origin::parse(&r.try_get::<String, _>("origin")?)?,
        estimate: Estimate {
            cost_micros: r.try_get("est_cost_micros")?,
            tokens: tokens("est_tokens")?.ok_or_else(|| {
                BudgetError::Corrupt(format!("reservation {id} has no token estimate"))
            })?,
        },
        created_at: parse_ts(&r.try_get::<String, _>("created_at")?)?,
        expires_at: parse_ts(&r.try_get::<String, _>("expires_at")?)?,
        settled_at: settled_at.as_deref().map(parse_ts).transpose()?,
        actual,
    })
}
