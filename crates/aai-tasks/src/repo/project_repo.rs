use super::{parse_enum, parse_id};
use crate::model::Project;
use aai_core::id::{CompanyId, ProjectId};
use aai_storage::{StorageError, parse_ts, ts};
use sqlx::{Row, SqlitePool};

#[derive(Clone)]
pub struct ProjectRepo {
    pool: SqlitePool,
}

const COLS: &str = "id, company_id, name, description, objectives, status, created_at, updated_at";

impl ProjectRepo {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    pub async fn insert(&self, p: &Project) -> Result<(), StorageError> {
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "INSERT INTO projects ({COLS}) VALUES (?,?,?,?,?,?,?,?)"
        )))
        .bind(p.id.to_string())
        .bind(p.company.to_string())
        .bind(&p.name)
        .bind(&p.description)
        .bind(serde_json::to_string(&p.objectives)?)
        .bind(p.status.as_str())
        .bind(ts(p.created_at))
        .bind(ts(p.updated_at))
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Persist every mutable field. Returns whether the project existed.
    pub async fn update(&self, p: &Project) -> Result<bool, StorageError> {
        let r = sqlx::query("UPDATE projects SET name=?, description=?, objectives=?, status=?, updated_at=? WHERE id=?")
            .bind(&p.name)
            .bind(&p.description)
            .bind(serde_json::to_string(&p.objectives)?)
            .bind(p.status.as_str())
            .bind(ts(p.updated_at))
            .bind(p.id.to_string())
            .execute(&self.pool)
            .await?;
        Ok(r.rows_affected() > 0)
    }

    pub async fn get(&self, id: ProjectId) -> Result<Option<Project>, StorageError> {
        let row = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {COLS} FROM projects WHERE id=?"
        )))
        .bind(id.to_string())
        .fetch_optional(&self.pool)
        .await?;
        row.map(|r| from_row(&r)).transpose()
    }

    /// Oldest first.
    pub async fn list_by_company(&self, company: CompanyId) -> Result<Vec<Project>, StorageError> {
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {COLS} FROM projects WHERE company_id=? ORDER BY created_at, id"
        )))
        .bind(company.to_string())
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(from_row).collect()
    }
}

fn from_row(r: &sqlx::sqlite::SqliteRow) -> Result<Project, StorageError> {
    Ok(Project {
        id: parse_id(r.get("id"), "project")?,
        company: parse_id(r.get("company_id"), "company")?,
        name: r.get("name"),
        description: r.get("description"),
        objectives: serde_json::from_str(r.get("objectives"))?,
        status: parse_enum(r.get("status"))?,
        created_at: parse_ts(r.get("created_at"))?,
        updated_at: parse_ts(r.get("updated_at"))?,
    })
}
