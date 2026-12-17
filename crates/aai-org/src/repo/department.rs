use super::{parse_id, parse_opt_id, parse_opt_ts};
use crate::model::Department;
use aai_core::id::{CompanyId, DepartmentId};
use aai_storage::{StorageError, parse_ts, ts};
use sqlx::sqlite::SqliteRow;
use sqlx::{Row, SqliteConnection};

/// Persistence for [`Department`].
pub struct DepartmentRepo;

const SELECT: &str = "SELECT id, company_id, parent_id, name, description, head_id, created_at, updated_at FROM departments";

impl DepartmentRepo {
    pub async fn insert(conn: &mut SqliteConnection, d: &Department) -> Result<(), StorageError> {
        sqlx::query(
            "INSERT INTO departments (id, company_id, parent_id, name, description, head_id, created_at, updated_at)
             VALUES (?,?,?,?,?,?,?,?)",
        )
        .bind(d.id.to_string())
        .bind(d.company_id.to_string())
        .bind(d.parent_id.map(|p| p.to_string()))
        .bind(&d.name)
        .bind(&d.description)
        .bind(d.head_id.map(|h| h.to_string()))
        .bind(ts(d.created_at))
        .bind(ts(d.updated_at))
        .execute(conn)
        .await?;
        Ok(())
    }

    /// Persist every mutable field. Returns whether the row existed.
    pub async fn update(conn: &mut SqliteConnection, d: &Department) -> Result<bool, StorageError> {
        let r = sqlx::query("UPDATE departments SET parent_id=?, name=?, description=?, head_id=?, updated_at=? WHERE id=?")
            .bind(d.parent_id.map(|p| p.to_string()))
            .bind(&d.name)
            .bind(&d.description)
            .bind(d.head_id.map(|h| h.to_string()))
            .bind(ts(d.updated_at))
            .bind(d.id.to_string())
            .execute(conn)
            .await?;
        Ok(r.rows_affected() > 0)
    }

    pub async fn delete(
        conn: &mut SqliteConnection,
        id: DepartmentId,
    ) -> Result<bool, StorageError> {
        let r = sqlx::query("DELETE FROM departments WHERE id=?")
            .bind(id.to_string())
            .execute(conn)
            .await?;
        Ok(r.rows_affected() > 0)
    }

    pub async fn get(
        conn: &mut SqliteConnection,
        id: DepartmentId,
    ) -> Result<Option<Department>, StorageError> {
        let row = sqlx::query(sqlx::AssertSqlSafe(format!("{SELECT} WHERE id=?")))
            .bind(id.to_string())
            .fetch_optional(conn)
            .await?;
        row.as_ref().map(from_row).transpose()
    }

    /// Departments of a company in creation order.
    pub async fn list_by_company(
        conn: &mut SqliteConnection,
        company: CompanyId,
    ) -> Result<Vec<Department>, StorageError> {
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "{SELECT} WHERE company_id=? ORDER BY created_at, id"
        )))
        .bind(company.to_string())
        .fetch_all(conn)
        .await?;
        rows.iter().map(from_row).collect()
    }
}

fn from_row(r: &SqliteRow) -> Result<Department, StorageError> {
    let id: String = r.try_get("id")?;
    let company_id: String = r.try_get("company_id")?;
    let created_at = parse_ts(r.try_get("created_at")?)?;
    Ok(Department {
        id: parse_id("department", &id)?,
        company_id: parse_id("company", &company_id)?,
        parent_id: parse_opt_id("department", r.try_get("parent_id")?)?,
        name: r.try_get("name")?,
        description: r.try_get("description")?,
        head_id: parse_opt_id("employee", r.try_get("head_id")?)?,
        created_at,
        // Rows written before migration 0002 have no updated_at.
        updated_at: parse_opt_ts(r.try_get("updated_at")?)?.unwrap_or(created_at),
    })
}
