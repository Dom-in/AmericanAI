//! Rows of `budget_incidents`.

use crate::error::{BudgetError, BudgetResult};
use crate::model::{
    CapReading, Incident, IncidentId, IncidentKind, IncidentRef, ResolutionKind, Scope,
};
use crate::money::Metric;
use crate::period::{Period, Span};
use crate::store::{parse_id, parse_opt_employee};
use aai_core::id::CompanyId;
use aai_storage::{parse_ts, ts};
use chrono::{DateTime, Utc};
use sqlx::sqlite::SqliteRow;
use sqlx::{Row, SqliteConnection};

const COLUMNS: &str = "SELECT id, company_id, employee_id, kind, period, metric, period_start, period_end,
    cap_amount, currency, used_amount, opened_at, resolution, resolved_by, resolved_at, new_cap_amount, note
    FROM budget_incidents";

const SAME_KEY: &str = "SELECT id FROM budget_incidents
    WHERE company_id = ?1 AND COALESCE(employee_id, '') = COALESCE(?2, '') AND kind = ?3
      AND period = ?4 AND metric = ?5 AND period_start = ?6 AND cap_amount = ?7";

/// Record an incident for a cap reading, once per cap, kind, period and cap
/// amount. Returns the existing incident when there already is one.
pub(crate) async fn open(
    conn: &mut SqliteConnection,
    reading: &CapReading,
    kind: IncidentKind,
    now: DateTime<Utc>,
) -> BudgetResult<IncidentRef> {
    let cap = &reading.cap;
    let id = IncidentId::new();
    let company = cap.scope.company.to_string();
    let employee = cap.scope.employee.map(|e| e.to_string());
    let amount = cap.limit.stored_amount()?;
    // DO NOTHING applies to the uniqueness constraint only; any other
    // constraint failure is still an error.
    let inserted = sqlx::query(
        "INSERT INTO budget_incidents (id, company_id, employee_id, kind, period, metric, period_start,
            period_end, cap_amount, currency, used_amount, opened_at, status)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 'open') ON CONFLICT DO NOTHING",
    )
    .bind(id.to_string())
    .bind(&company)
    .bind(&employee)
    .bind(kind.as_str())
    .bind(cap.period.as_str())
    .bind(cap.limit.metric().as_str())
    .bind(ts(reading.span.start))
    .bind(ts(reading.span.end))
    .bind(amount)
    .bind(cap.limit.currency().map(|c| c.as_str().to_string()))
    .bind(reading.used())
    .bind(ts(now))
    .execute(&mut *conn)
    .await?
    .rows_affected();
    if inserted == 1 {
        return Ok(IncidentRef {
            id,
            newly_opened: true,
        });
    }
    let (existing,): (String,) = sqlx::query_as(SAME_KEY)
        .bind(&company)
        .bind(&employee)
        .bind(kind.as_str())
        .bind(cap.period.as_str())
        .bind(cap.limit.metric().as_str())
        .bind(ts(reading.span.start))
        .bind(amount)
        .fetch_one(&mut *conn)
        .await?;
    Ok(IncidentRef {
        id: parse_id("incident id", &existing)?,
        newly_opened: false,
    })
}

pub(crate) async fn get(conn: &mut SqliteConnection, id: IncidentId) -> BudgetResult<Incident> {
    let row = sqlx::query(sqlx::AssertSqlSafe(format!("{COLUMNS} WHERE id = ?")))
        .bind(id.to_string())
        .fetch_optional(&mut *conn)
        .await?
        .ok_or_else(|| BudgetError::not_found("budget incident", id))?;
    from_row(&row)
}

pub(crate) async fn list(
    conn: &mut SqliteConnection,
    company: CompanyId,
    open_only: bool,
) -> BudgetResult<Vec<Incident>> {
    let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
        "{COLUMNS} WHERE company_id = ?1 AND (?2 = 0 OR status = 'open') ORDER BY opened_at DESC, id DESC"
    )))
    .bind(company.to_string())
    .bind(i64::from(open_only))
    .fetch_all(&mut *conn)
    .await?;
    rows.iter().map(from_row).collect()
}

/// Mark an open incident resolved. Fails with a conflict if it is not open.
pub(crate) async fn resolve(
    conn: &mut SqliteConnection,
    id: IncidentId,
    resolution: &'static str,
    actor: &str,
    now: DateTime<Utc>,
    new_cap_amount: Option<i64>,
    note: Option<&str>,
) -> BudgetResult<()> {
    let n = sqlx::query(
        "UPDATE budget_incidents SET status = 'resolved', resolution = ?, resolved_by = ?, resolved_at = ?,
             new_cap_amount = ?, note = ? WHERE id = ? AND status = 'open'",
    )
    .bind(resolution)
    .bind(actor)
    .bind(ts(now))
    .bind(new_cap_amount)
    .bind(note)
    .bind(id.to_string())
    .execute(&mut *conn)
    .await?
    .rows_affected();
    if n != 1 {
        return Err(BudgetError::Conflict(format!(
            "budget incident {id} is no longer open"
        )));
    }
    Ok(())
}

fn from_row(r: &SqliteRow) -> BudgetResult<Incident> {
    let opt_ts = |col: &str| -> BudgetResult<Option<DateTime<Utc>>> {
        let s: Option<String> = r.try_get(col)?;
        Ok(s.as_deref().map(parse_ts).transpose()?)
    };
    let resolution: Option<String> = r.try_get("resolution")?;
    Ok(Incident {
        id: parse_id("incident id", &r.try_get::<String, _>("id")?)?,
        scope: Scope {
            company: parse_id("company id", &r.try_get::<String, _>("company_id")?)?,
            employee: parse_opt_employee(r.try_get("employee_id")?)?,
        },
        kind: IncidentKind::parse(&r.try_get::<String, _>("kind")?)?,
        period: Period::parse(&r.try_get::<String, _>("period")?)?,
        metric: Metric::parse(&r.try_get::<String, _>("metric")?)?,
        span: Span {
            start: parse_ts(&r.try_get::<String, _>("period_start")?)?,
            end: parse_ts(&r.try_get::<String, _>("period_end")?)?,
        },
        cap_amount: r.try_get("cap_amount")?,
        currency: r.try_get("currency")?,
        used_units: r.try_get("used_amount")?,
        opened_at: parse_ts(&r.try_get::<String, _>("opened_at")?)?,
        resolution: resolution
            .as_deref()
            .map(ResolutionKind::parse)
            .transpose()?,
        resolved_by: r.try_get("resolved_by")?,
        resolved_at: opt_ts("resolved_at")?,
        new_cap_amount: r.try_get("new_cap_amount")?,
        note: r.try_get("note")?,
    })
}
