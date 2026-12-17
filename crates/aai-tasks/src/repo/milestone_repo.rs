use super::{parse_id, parse_opt_id};
use crate::ids::MilestoneId;
use crate::milestone::MilestoneRecord;
use aai_core::id::{CompanyId, ProjectId};
use aai_storage::{StorageError, parse_ts, ts};
use sqlx::{Row, SqlitePool};

#[derive(Clone)]
pub struct MilestoneRepo {
    pool: SqlitePool,
}

const COLS: &str = "id, company_id, project_id, name, description, due_date, phase, sort_order, \
                    reached_at, first_reached_at, reach_count, created_at, updated_at";

impl MilestoneRepo {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    pub async fn insert(&self, m: &MilestoneRecord) -> Result<(), StorageError> {
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "INSERT INTO task_milestones ({COLS}) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?)"
        )))
        .bind(m.id.to_string())
        .bind(m.company.to_string())
        .bind(m.project.map(|p| p.to_string()))
        .bind(&m.name)
        .bind(&m.description)
        .bind(m.due_date.map(ts))
        .bind(&m.phase)
        .bind(m.order)
        .bind(m.reached_at.map(ts))
        .bind(m.first_reached_at.map(ts))
        .bind(i64::from(m.reach_count))
        .bind(ts(m.created_at))
        .bind(ts(m.updated_at))
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Persist every mutable field. Returns whether the milestone existed.
    pub async fn update(&self, m: &MilestoneRecord) -> Result<bool, StorageError> {
        let r = sqlx::query(
            "UPDATE task_milestones SET name=?, description=?, due_date=?, phase=?, sort_order=?,
             reached_at=?, first_reached_at=?, reach_count=?, updated_at=? WHERE id=?",
        )
        .bind(&m.name)
        .bind(&m.description)
        .bind(m.due_date.map(ts))
        .bind(&m.phase)
        .bind(m.order)
        .bind(m.reached_at.map(ts))
        .bind(m.first_reached_at.map(ts))
        .bind(i64::from(m.reach_count))
        .bind(ts(m.updated_at))
        .bind(m.id.to_string())
        .execute(&self.pool)
        .await?;
        Ok(r.rows_affected() > 0)
    }

    /// Delete a milestone; its tasks are detached by the foreign key. Returns whether it existed.
    pub async fn delete(&self, id: MilestoneId) -> Result<bool, StorageError> {
        let r = sqlx::query("DELETE FROM task_milestones WHERE id=?")
            .bind(id.to_string())
            .execute(&self.pool)
            .await?;
        Ok(r.rows_affected() > 0)
    }

    pub async fn get(&self, id: MilestoneId) -> Result<Option<MilestoneRecord>, StorageError> {
        let row = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {COLS} FROM task_milestones WHERE id=?"
        )))
        .bind(id.to_string())
        .fetch_optional(&self.pool)
        .await?;
        row.map(|r| from_row(&r)).transpose()
    }

    /// A company's milestones in roadmap order, optionally only those of one project.
    pub async fn list(
        &self,
        company: CompanyId,
        project: Option<ProjectId>,
    ) -> Result<Vec<MilestoneRecord>, StorageError> {
        let rows = match project {
            Some(p) => {
                sqlx::query(sqlx::AssertSqlSafe(format!(
                    "SELECT {COLS} FROM task_milestones WHERE company_id=? AND project_id=?
                     ORDER BY sort_order, created_at, id"
                )))
                .bind(company.to_string())
                .bind(p.to_string())
                .fetch_all(&self.pool)
                .await?
            }
            None => {
                sqlx::query(sqlx::AssertSqlSafe(format!(
                    "SELECT {COLS} FROM task_milestones WHERE company_id=?
                     ORDER BY sort_order, created_at, id"
                )))
                .bind(company.to_string())
                .fetch_all(&self.pool)
                .await?
            }
        };
        rows.iter().map(from_row).collect()
    }

    /// The highest `sort_order` among a company's milestones (0 when it has none).
    pub async fn max_order(&self, company: CompanyId) -> Result<i64, StorageError> {
        let (max,): (i64,) = sqlx::query_as(
            "SELECT COALESCE(MAX(sort_order), 0) FROM task_milestones WHERE company_id = ?",
        )
        .bind(company.to_string())
        .fetch_one(&self.pool)
        .await?;
        Ok(max)
    }
}

fn from_row(r: &sqlx::sqlite::SqliteRow) -> Result<MilestoneRecord, StorageError> {
    let opt_ts = |col: &str| {
        r.get::<Option<String>, _>(col)
            .map(|s| parse_ts(&s))
            .transpose()
    };
    let reach_count: i64 = r.get("reach_count");
    Ok(MilestoneRecord {
        id: parse_id(r.get("id"), "milestone")?,
        company: parse_id(r.get("company_id"), "company")?,
        project: parse_opt_id(r.get("project_id"), "project")?,
        name: r.get("name"),
        description: r.get("description"),
        due_date: opt_ts("due_date")?,
        phase: r.get("phase"),
        order: r.get("sort_order"),
        reached_at: opt_ts("reached_at")?,
        first_reached_at: opt_ts("first_reached_at")?,
        reach_count: u32::try_from(reach_count)
            .map_err(|_| StorageError::Corrupt(format!("milestone reach_count {reach_count}")))?,
        created_at: parse_ts(r.get("created_at"))?,
        updated_at: parse_ts(r.get("updated_at"))?,
    })
}
