//! Resolving organisational filters to sets of ids.

use crate::error::AnalyticsResult;
use crate::filter::Filter;
use crate::sql::Sql;
use sqlx::{Row, SqlitePool};
use std::collections::HashMap;

/// One employee as analytics needs it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct EmployeeRef {
    pub id: String,
    pub name: String,
    pub title: String,
    pub company_id: String,
    pub department_id: Option<String>,
    pub status: String,
}

/// Employees selected by the company / department / employee dimensions of a
/// filter. `None` when the filter restricts none of those (no restriction).
pub(crate) async fn employees_in_scope(
    pool: &SqlitePool,
    filter: &Filter,
) -> AnalyticsResult<Option<HashMap<String, EmployeeRef>>> {
    if filter.company.is_none() && filter.department.is_none() && filter.employee.is_none() {
        return Ok(None);
    }
    Ok(Some(load_employees(pool, filter).await?))
}

/// Employees matching the organisational dimensions of the filter (all
/// employees when none is set).
pub(crate) async fn load_employees(
    pool: &SqlitePool,
    filter: &Filter,
) -> AnalyticsResult<HashMap<String, EmployeeRef>> {
    let mut sql = Sql::new(
        "SELECT id, name, title, company_id, department_id, status FROM employees WHERE 1 = 1",
    );
    if let Some(c) = filter.company {
        sql.push_bind("AND company_id = ?", c.to_string());
    }
    if let Some(d) = filter.department {
        sql.push_bind("AND department_id = ?", d.to_string());
    }
    if let Some(e) = filter.employee {
        sql.push_bind("AND id = ?", e.to_string());
    }
    let rows = sql.fetch_all(pool).await?;
    rows.iter()
        .map(|r| {
            let id: String = r.try_get("id")?;
            Ok((
                id.clone(),
                EmployeeRef {
                    id,
                    name: r.try_get("name")?,
                    title: r.try_get("title")?,
                    company_id: r.try_get("company_id")?,
                    department_id: r.try_get("department_id")?,
                    status: r.try_get("status")?,
                },
            ))
        })
        .collect()
}

/// Department id -> name for a company (or all companies).
pub(crate) async fn department_names(
    pool: &SqlitePool,
    filter: &Filter,
) -> AnalyticsResult<HashMap<String, String>> {
    let mut sql = Sql::new("SELECT id, name FROM departments WHERE 1 = 1");
    if let Some(c) = filter.company {
        sql.push_bind("AND company_id = ?", c.to_string());
    }
    let rows = sql.fetch_all(pool).await?;
    rows.iter()
        .map(|r| Ok((r.try_get("id")?, r.try_get("name")?)))
        .collect()
}

/// Whether an event attributed to `employee_id` passes an employee scope.
/// Events without an employee cannot be attributed and fail any restriction.
pub(crate) fn in_scope<V>(scope: &Option<HashMap<String, V>>, employee_id: Option<&str>) -> bool {
    match (scope, employee_id) {
        (None, _) => true,
        (Some(set), Some(id)) => set.contains_key(id),
        (Some(_), None) => false,
    }
}
