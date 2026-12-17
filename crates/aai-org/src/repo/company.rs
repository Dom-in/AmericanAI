use super::parse_id;
use crate::model::Company;
use aai_core::id::CompanyId;
use aai_storage::{StorageError, parse_ts, ts};
use sqlx::sqlite::SqliteRow;
use sqlx::{Row, SqliteConnection};

/// Persistence for [`Company`].
pub struct CompanyRepo;

const SELECT: &str = "SELECT id, name, description, mission, monthly_budget_usd, policy, created_at, updated_at FROM companies";

impl CompanyRepo {
    pub async fn insert(conn: &mut SqliteConnection, c: &Company) -> Result<(), StorageError> {
        sqlx::query(
            "INSERT INTO companies (id, name, description, mission, monthly_budget_usd, policy, created_at, updated_at)
             VALUES (?,?,?,?,?,?,?,?)",
        )
        .bind(c.id.to_string())
        .bind(&c.name)
        .bind(&c.description)
        .bind(&c.mission)
        .bind(c.monthly_budget_usd)
        .bind(serde_json::to_string(&c.policy)?)
        .bind(ts(c.created_at))
        .bind(ts(c.updated_at))
        .execute(conn)
        .await?;
        Ok(())
    }

    /// Persist every mutable field. Returns whether the row existed.
    pub async fn update(conn: &mut SqliteConnection, c: &Company) -> Result<bool, StorageError> {
        let r = sqlx::query(
            "UPDATE companies SET name=?, description=?, mission=?, monthly_budget_usd=?, policy=?, updated_at=? WHERE id=?",
        )
        .bind(&c.name)
        .bind(&c.description)
        .bind(&c.mission)
        .bind(c.monthly_budget_usd)
        .bind(serde_json::to_string(&c.policy)?)
        .bind(ts(c.updated_at))
        .bind(c.id.to_string())
        .execute(conn)
        .await?;
        Ok(r.rows_affected() > 0)
    }

    /// Delete the company; departments and employees go with it (FK cascade).
    pub async fn delete(conn: &mut SqliteConnection, id: CompanyId) -> Result<bool, StorageError> {
        let r = sqlx::query("DELETE FROM companies WHERE id=?")
            .bind(id.to_string())
            .execute(conn)
            .await?;
        Ok(r.rows_affected() > 0)
    }

    pub async fn get(
        conn: &mut SqliteConnection,
        id: CompanyId,
    ) -> Result<Option<Company>, StorageError> {
        let row = sqlx::query(sqlx::AssertSqlSafe(format!("{SELECT} WHERE id=?")))
            .bind(id.to_string())
            .fetch_optional(conn)
            .await?;
        row.as_ref().map(from_row).transpose()
    }

    /// All companies, oldest first.
    pub async fn list(conn: &mut SqliteConnection) -> Result<Vec<Company>, StorageError> {
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "{SELECT} ORDER BY created_at, id"
        )))
        .fetch_all(conn)
        .await?;
        rows.iter().map(from_row).collect()
    }
}

fn from_row(r: &SqliteRow) -> Result<Company, StorageError> {
    let id: String = r.try_get("id")?;
    Ok(Company {
        id: parse_id("company", &id)?,
        name: r.try_get("name")?,
        description: r.try_get("description")?,
        mission: r.try_get("mission")?,
        monthly_budget_usd: r.try_get("monthly_budget_usd")?,
        policy: serde_json::from_str(r.try_get("policy")?)?,
        created_at: parse_ts(r.try_get("created_at")?)?,
        updated_at: parse_ts(r.try_get("updated_at")?)?,
    })
}
