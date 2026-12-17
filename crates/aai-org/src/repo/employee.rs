use super::{enum_parse, enum_str, parse_id, parse_opt_id, parse_opt_ts};
use crate::model::Employee;
use aai_core::id::{CompanyId, EmployeeId};
use aai_storage::{StorageError, parse_ts, ts};
use sqlx::sqlite::SqliteRow;
use sqlx::{Row, SqliteConnection};

/// Persistence for [`Employee`]. Employees are never deleted individually
/// (retirement is a status); rows only disappear when their company is deleted.
pub struct EmployeeRepo;

const SELECT: &str = "SELECT id, company_id, department_id, manager_id, name, title, role_kind, description, profile, \
                      status, created_at, updated_at, last_active_at FROM employees";

impl EmployeeRepo {
    pub async fn insert(conn: &mut SqliteConnection, e: &Employee) -> Result<(), StorageError> {
        sqlx::query(
            "INSERT INTO employees (id, company_id, department_id, manager_id, name, title, role_kind, description,
                                    profile, status, created_at, updated_at, last_active_at)
             VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?)",
        )
        .bind(e.id.to_string())
        .bind(e.company_id.to_string())
        .bind(e.department_id.map(|d| d.to_string()))
        .bind(e.manager_id.map(|m| m.to_string()))
        .bind(&e.name)
        .bind(&e.title)
        .bind(enum_str(&e.role_kind)?)
        .bind(&e.description)
        .bind(serde_json::to_string(&e.profile)?)
        .bind(enum_str(&e.status)?)
        .bind(ts(e.created_at))
        .bind(ts(e.updated_at))
        .bind(e.last_active_at.map(ts))
        .execute(conn)
        .await?;
        Ok(())
    }

    /// Persist every mutable field. Returns whether the row existed.
    pub async fn update(conn: &mut SqliteConnection, e: &Employee) -> Result<bool, StorageError> {
        let r = sqlx::query(
            "UPDATE employees SET department_id=?, manager_id=?, name=?, title=?, role_kind=?, description=?, profile=?,
                                  status=?, updated_at=?, last_active_at=? WHERE id=?",
        )
        .bind(e.department_id.map(|d| d.to_string()))
        .bind(e.manager_id.map(|m| m.to_string()))
        .bind(&e.name)
        .bind(&e.title)
        .bind(enum_str(&e.role_kind)?)
        .bind(&e.description)
        .bind(serde_json::to_string(&e.profile)?)
        .bind(enum_str(&e.status)?)
        .bind(ts(e.updated_at))
        .bind(e.last_active_at.map(ts))
        .bind(e.id.to_string())
        .execute(conn)
        .await?;
        Ok(r.rows_affected() > 0)
    }

    pub async fn get(
        conn: &mut SqliteConnection,
        id: EmployeeId,
    ) -> Result<Option<Employee>, StorageError> {
        let row = sqlx::query(sqlx::AssertSqlSafe(format!("{SELECT} WHERE id=?")))
            .bind(id.to_string())
            .fetch_optional(conn)
            .await?;
        row.as_ref().map(from_row).transpose()
    }

    /// Every employee of a company, retired ones included, in hiring order.
    pub async fn list_by_company(
        conn: &mut SqliteConnection,
        company: CompanyId,
    ) -> Result<Vec<Employee>, StorageError> {
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "{SELECT} WHERE company_id=? ORDER BY created_at, id"
        )))
        .bind(company.to_string())
        .fetch_all(conn)
        .await?;
        rows.iter().map(from_row).collect()
    }
}

fn from_row(r: &SqliteRow) -> Result<Employee, StorageError> {
    let id: String = r.try_get("id")?;
    let company_id: String = r.try_get("company_id")?;
    let created_at = parse_ts(r.try_get("created_at")?)?;
    Ok(Employee {
        id: parse_id("employee", &id)?,
        company_id: parse_id("company", &company_id)?,
        department_id: parse_opt_id("department", r.try_get("department_id")?)?,
        manager_id: parse_opt_id("employee", r.try_get("manager_id")?)?,
        name: r.try_get("name")?,
        title: r.try_get("title")?,
        role_kind: enum_parse(r.try_get("role_kind")?)?,
        description: r.try_get("description")?,
        status: enum_parse(r.try_get("status")?)?,
        profile: serde_json::from_str(r.try_get("profile")?)?,
        created_at,
        // Rows written before migration 0002 have no updated_at.
        updated_at: parse_opt_ts(r.try_get("updated_at")?)?.unwrap_or(created_at),
        last_active_at: parse_opt_ts(r.try_get("last_active_at")?)?,
    })
}
