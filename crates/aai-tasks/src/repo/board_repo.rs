use super::{parse_enum, parse_id};
use crate::board::CustomStatus;
use crate::ids::{CustomStatusId, SavedViewId};
use crate::view::SavedView;
use aai_core::id::CompanyId;
use aai_storage::{StorageError, parse_ts, ts};
use sqlx::{Row, SqlitePool};

/// Custom board columns and saved views: per-company presentation settings.
#[derive(Clone)]
pub struct BoardRepo {
    pool: SqlitePool,
}

const STATUS_COLS: &str = "id, company_id, name, colour, maps_to, sort_order, created_at";
const VIEW_COLS: &str = "id, company_id, name, filter, sort, layout, created_at, updated_at";

impl BoardRepo {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    pub async fn insert_status(&self, s: &CustomStatus) -> Result<(), StorageError> {
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "INSERT INTO task_custom_statuses ({STATUS_COLS}) VALUES (?,?,?,?,?,?,?)"
        )))
        .bind(s.id.to_string())
        .bind(s.company.to_string())
        .bind(&s.name)
        .bind(&s.colour)
        .bind(s.maps_to.as_str())
        .bind(s.order)
        .bind(ts(s.created_at))
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Returns whether the custom status existed.
    pub async fn update_status(&self, s: &CustomStatus) -> Result<bool, StorageError> {
        let r = sqlx::query(
            "UPDATE task_custom_statuses SET name=?, colour=?, maps_to=?, sort_order=? WHERE id=?",
        )
        .bind(&s.name)
        .bind(&s.colour)
        .bind(s.maps_to.as_str())
        .bind(s.order)
        .bind(s.id.to_string())
        .execute(&self.pool)
        .await?;
        Ok(r.rows_affected() > 0)
    }

    /// Returns whether the custom status existed.
    pub async fn delete_status(&self, id: CustomStatusId) -> Result<bool, StorageError> {
        let r = sqlx::query("DELETE FROM task_custom_statuses WHERE id=?")
            .bind(id.to_string())
            .execute(&self.pool)
            .await?;
        Ok(r.rows_affected() > 0)
    }

    pub async fn get_status(
        &self,
        id: CustomStatusId,
    ) -> Result<Option<CustomStatus>, StorageError> {
        let row = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {STATUS_COLS} FROM task_custom_statuses WHERE id=?"
        )))
        .bind(id.to_string())
        .fetch_optional(&self.pool)
        .await?;
        row.map(|r| status_from_row(&r)).transpose()
    }

    /// A company's custom statuses in column order.
    pub async fn list_statuses(
        &self,
        company: CompanyId,
    ) -> Result<Vec<CustomStatus>, StorageError> {
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {STATUS_COLS} FROM task_custom_statuses WHERE company_id=?
             ORDER BY sort_order, name, id"
        )))
        .bind(company.to_string())
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(status_from_row).collect()
    }

    /// Whether another custom status of the company already uses this name (case-insensitive).
    pub async fn status_name_taken(
        &self,
        company: CompanyId,
        name: &str,
        except: Option<CustomStatusId>,
    ) -> Result<bool, StorageError> {
        let rows = sqlx::query(
            "SELECT id FROM task_custom_statuses WHERE company_id=? AND lower(name)=lower(?)",
        )
        .bind(company.to_string())
        .bind(name)
        .fetch_all(&self.pool)
        .await?;
        let except = except.map(|e| e.to_string());
        Ok(rows
            .iter()
            .any(|r| Some(r.get::<String, _>("id")) != except))
    }

    pub async fn insert_view(&self, v: &SavedView) -> Result<(), StorageError> {
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "INSERT INTO task_saved_views ({VIEW_COLS}) VALUES (?,?,?,?,?,?,?,?)"
        )))
        .bind(v.id.to_string())
        .bind(v.company.to_string())
        .bind(&v.name)
        .bind(serde_json::to_string(&v.filter)?)
        .bind(serde_json::to_string(&v.sort)?)
        .bind(v.layout.as_str())
        .bind(ts(v.created_at))
        .bind(ts(v.updated_at))
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Returns whether the view existed.
    pub async fn update_view(&self, v: &SavedView) -> Result<bool, StorageError> {
        let r = sqlx::query(
            "UPDATE task_saved_views SET name=?, filter=?, sort=?, layout=?, updated_at=? WHERE id=?",
        )
        .bind(&v.name)
        .bind(serde_json::to_string(&v.filter)?)
        .bind(serde_json::to_string(&v.sort)?)
        .bind(v.layout.as_str())
        .bind(ts(v.updated_at))
        .bind(v.id.to_string())
        .execute(&self.pool)
        .await?;
        Ok(r.rows_affected() > 0)
    }

    /// Returns whether the view existed.
    pub async fn delete_view(&self, id: SavedViewId) -> Result<bool, StorageError> {
        let r = sqlx::query("DELETE FROM task_saved_views WHERE id=?")
            .bind(id.to_string())
            .execute(&self.pool)
            .await?;
        Ok(r.rows_affected() > 0)
    }

    pub async fn get_view(&self, id: SavedViewId) -> Result<Option<SavedView>, StorageError> {
        let row = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {VIEW_COLS} FROM task_saved_views WHERE id=?"
        )))
        .bind(id.to_string())
        .fetch_optional(&self.pool)
        .await?;
        row.map(|r| view_from_row(&r)).transpose()
    }

    /// A company's saved views by name.
    pub async fn list_views(&self, company: CompanyId) -> Result<Vec<SavedView>, StorageError> {
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {VIEW_COLS} FROM task_saved_views WHERE company_id=? ORDER BY name, id"
        )))
        .bind(company.to_string())
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(view_from_row).collect()
    }

    /// Whether another view of the company already uses this name (case-insensitive).
    pub async fn view_name_taken(
        &self,
        company: CompanyId,
        name: &str,
        except: Option<SavedViewId>,
    ) -> Result<bool, StorageError> {
        let rows = sqlx::query(
            "SELECT id FROM task_saved_views WHERE company_id=? AND lower(name)=lower(?)",
        )
        .bind(company.to_string())
        .bind(name)
        .fetch_all(&self.pool)
        .await?;
        let except = except.map(|e| e.to_string());
        Ok(rows
            .iter()
            .any(|r| Some(r.get::<String, _>("id")) != except))
    }
}

fn status_from_row(r: &sqlx::sqlite::SqliteRow) -> Result<CustomStatus, StorageError> {
    Ok(CustomStatus {
        id: parse_id(r.get("id"), "custom status")?,
        company: parse_id(r.get("company_id"), "company")?,
        name: r.get("name"),
        colour: r.get("colour"),
        maps_to: parse_enum(r.get("maps_to"))?,
        order: r.get("sort_order"),
        created_at: parse_ts(r.get("created_at"))?,
    })
}

fn view_from_row(r: &sqlx::sqlite::SqliteRow) -> Result<SavedView, StorageError> {
    Ok(SavedView {
        id: parse_id(r.get("id"), "saved view")?,
        company: parse_id(r.get("company_id"), "company")?,
        name: r.get("name"),
        filter: serde_json::from_str(r.get("filter"))?,
        sort: serde_json::from_str(r.get("sort"))?,
        layout: parse_enum(r.get("layout"))?,
        created_at: parse_ts(r.get("created_at"))?,
        updated_at: parse_ts(r.get("updated_at"))?,
    })
}
