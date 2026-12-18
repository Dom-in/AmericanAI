//! Rows of `budget_caps` and `budget_settings`, plus the scope checks against
//! `companies` and `employees`. Every function works on a connection the
//! caller holds, so the gate can run it inside its own transaction.

use crate::error::{BudgetError, BudgetResult};
use crate::model::{Cap, CapId, Scope};
use crate::money::{Currency, Limit, Metric, Money};
use crate::period::Period;
use aai_core::id::{CompanyId, EmployeeId};
use aai_storage::{parse_ts, ts};
use chrono::{DateTime, Utc};
use sqlx::sqlite::SqliteRow;
use sqlx::{Row, SqliteConnection};
use std::str::FromStr;

const CAP_COLUMNS: &str = "SELECT id, company_id, employee_id, period, metric, amount, currency, updated_at, updated_by FROM budget_caps";

const SCOPE_CAPS: &str =
    "SELECT id, company_id, employee_id, period, metric, amount, currency, updated_at, updated_by
     FROM budget_caps WHERE company_id = ?1 AND (employee_id IS NULL OR employee_id = ?2)
     ORDER BY employee_id IS NOT NULL, period, metric";

const COMPANY_CAPS: &str = "SELECT id, company_id, employee_id, period, metric, amount, currency, updated_at, updated_by
     FROM budget_caps WHERE company_id = ?1 ORDER BY employee_id IS NOT NULL, employee_id, period, metric";

const ONE_CAP: &str =
    "SELECT id, company_id, employee_id, period, metric, amount, currency, updated_at, updated_by
     FROM budget_caps WHERE company_id = ?1 AND COALESCE(employee_id, '') = COALESCE(?2, '')
       AND period = ?3 AND metric = ?4";

/// Make sure the company exists and the employee (if any) belongs to it.
pub(crate) async fn check_scope(conn: &mut SqliteConnection, scope: &Scope) -> BudgetResult<()> {
    let found: Option<(String,)> = sqlx::query_as("SELECT id FROM companies WHERE id = ?")
        .bind(scope.company.to_string())
        .fetch_optional(&mut *conn)
        .await?;
    if found.is_none() {
        return Err(BudgetError::not_found("company", scope.company));
    }
    if let Some(e) = scope.employee {
        let owner: Option<(String,)> =
            sqlx::query_as("SELECT company_id FROM employees WHERE id = ?")
                .bind(e.to_string())
                .fetch_optional(&mut *conn)
                .await?;
        match owner {
            None => return Err(BudgetError::not_found("employee", e)),
            Some((c,)) if c != scope.company.to_string() => {
                return Err(BudgetError::Invalid(format!(
                    "employee {e} does not belong to company {}",
                    scope.company
                )));
            }
            Some(_) => {}
        }
    }
    Ok(())
}

/// The caps that apply to `scope`: the company's own, plus the employee's.
pub(crate) async fn caps_for(conn: &mut SqliteConnection, scope: &Scope) -> BudgetResult<Vec<Cap>> {
    let rows = sqlx::query(SCOPE_CAPS)
        .bind(scope.company.to_string())
        .bind(scope.employee.map(|e| e.to_string()))
        .fetch_all(&mut *conn)
        .await?;
    rows.iter().map(cap_from_row).collect()
}

/// Every cap of a company, the company's first, then each employee's.
pub(crate) async fn company_caps(
    conn: &mut SqliteConnection,
    company: CompanyId,
) -> BudgetResult<Vec<Cap>> {
    let rows = sqlx::query(COMPANY_CAPS)
        .bind(company.to_string())
        .fetch_all(&mut *conn)
        .await?;
    rows.iter().map(cap_from_row).collect()
}

pub(crate) async fn find_cap(
    conn: &mut SqliteConnection,
    scope: &Scope,
    period: Period,
    metric: Metric,
) -> BudgetResult<Option<Cap>> {
    let row = sqlx::query(ONE_CAP)
        .bind(scope.company.to_string())
        .bind(scope.employee.map(|e| e.to_string()))
        .bind(period.as_str())
        .bind(metric.as_str())
        .fetch_optional(&mut *conn)
        .await?;
    row.as_ref().map(cap_from_row).transpose()
}

pub(crate) async fn cap_by_id(conn: &mut SqliteConnection, id: CapId) -> BudgetResult<Option<Cap>> {
    let row = sqlx::query(sqlx::AssertSqlSafe(format!("{CAP_COLUMNS} WHERE id = ?")))
        .bind(id.to_string())
        .fetch_optional(&mut *conn)
        .await?;
    row.as_ref().map(cap_from_row).transpose()
}

/// Insert or replace the cap for (scope, period, metric). Returns the stored cap.
pub(crate) async fn upsert_cap(
    conn: &mut SqliteConnection,
    scope: &Scope,
    period: Period,
    limit: &Limit,
    actor: &str,
    now: DateTime<Utc>,
) -> BudgetResult<Cap> {
    let amount = limit.stored_amount()?;
    let currency = limit.currency().map(|c| c.as_str().to_string());
    let existing = find_cap(conn, scope, period, limit.metric()).await?;
    let id = match &existing {
        Some(cap) => {
            sqlx::query(
                "UPDATE budget_caps SET amount = ?, currency = ?, updated_at = ?, updated_by = ? WHERE id = ?",
            )
            .bind(amount)
            .bind(&currency)
            .bind(ts(now))
            .bind(actor)
            .bind(cap.id.to_string())
            .execute(&mut *conn)
            .await?;
            cap.id
        }
        None => {
            let id = CapId::new();
            sqlx::query(
                "INSERT INTO budget_caps (id, company_id, employee_id, period, metric, amount, currency,
                    created_at, updated_at, updated_by) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            )
            .bind(id.to_string())
            .bind(scope.company.to_string())
            .bind(scope.employee.map(|e| e.to_string()))
            .bind(period.as_str())
            .bind(limit.metric().as_str())
            .bind(amount)
            .bind(&currency)
            .bind(ts(now))
            .bind(ts(now))
            .bind(actor)
            .execute(&mut *conn)
            .await?;
            id
        }
    };
    cap_by_id(conn, id)
        .await?
        .ok_or_else(|| BudgetError::Corrupt(format!("cap {id} vanished after it was written")))
}

pub(crate) async fn delete_cap(conn: &mut SqliteConnection, id: CapId) -> BudgetResult<()> {
    sqlx::query("DELETE FROM budget_caps WHERE id = ?")
        .bind(id.to_string())
        .execute(&mut *conn)
        .await?;
    Ok(())
}

/// Whether the company lets spend continue when a cost is unknown. Default: no.
pub(crate) async fn allow_unpriced(
    conn: &mut SqliteConnection,
    company: CompanyId,
) -> BudgetResult<bool> {
    let row: Option<(i64,)> =
        sqlx::query_as("SELECT allow_unpriced FROM budget_settings WHERE company_id = ?")
            .bind(company.to_string())
            .fetch_optional(&mut *conn)
            .await?;
    Ok(matches!(row, Some((1,))))
}

pub(crate) async fn set_allow_unpriced(
    conn: &mut SqliteConnection,
    company: CompanyId,
    allow: bool,
    actor: &str,
    now: DateTime<Utc>,
) -> BudgetResult<()> {
    sqlx::query(
        "INSERT INTO budget_settings (company_id, allow_unpriced, updated_at, updated_by) VALUES (?, ?, ?, ?)
         ON CONFLICT(company_id) DO UPDATE SET allow_unpriced = excluded.allow_unpriced,
             updated_at = excluded.updated_at, updated_by = excluded.updated_by",
    )
    .bind(company.to_string())
    .bind(i64::from(allow))
    .bind(ts(now))
    .bind(actor)
    .execute(&mut *conn)
    .await?;
    Ok(())
}

pub(crate) fn parse_id<T: FromStr>(what: &str, s: &str) -> BudgetResult<T> {
    s.parse()
        .map_err(|_| BudgetError::Corrupt(format!("{what} {s:?} is not a valid id")))
}

pub(crate) fn parse_opt_employee(s: Option<String>) -> BudgetResult<Option<EmployeeId>> {
    s.as_deref().map(|e| parse_id("employee id", e)).transpose()
}

fn cap_from_row(r: &SqliteRow) -> BudgetResult<Cap> {
    let id: String = r.try_get("id")?;
    let company: String = r.try_get("company_id")?;
    let metric = Metric::parse(&r.try_get::<String, _>("metric")?)?;
    let amount: i64 = r.try_get("amount")?;
    let currency: Option<String> = r.try_get("currency")?;
    let corrupt = |e: BudgetError| BudgetError::Corrupt(format!("cap {id}: {e}"));
    let limit = match (metric, currency) {
        (Metric::Money, Some(c)) => Limit::Money {
            amount: Money::new(amount, Currency::new(&c).map_err(corrupt)?).map_err(corrupt)?,
        },
        (Metric::Tokens, None) => Limit::Tokens {
            tokens: u64::try_from(amount)
                .map_err(|_| BudgetError::Corrupt(format!("cap {id}: negative token amount")))?,
        },
        _ => {
            return Err(BudgetError::Corrupt(format!(
                "cap {id}: currency does not match its metric"
            )));
        }
    };
    Ok(Cap {
        id: parse_id("cap id", &id)?,
        scope: Scope {
            company: parse_id("company id", &company)?,
            employee: parse_opt_employee(r.try_get("employee_id")?)?,
        },
        period: Period::parse(&r.try_get::<String, _>("period")?)?,
        limit,
        updated_at: parse_ts(&r.try_get::<String, _>("updated_at")?)?,
        updated_by: r.try_get("updated_by")?,
    })
}
