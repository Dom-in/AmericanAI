use super::parse_opt_id;
use aai_core::id::{CompanyId, EmployeeId, TaskId};
use aai_storage::{StorageError, ts};
use chrono::{DateTime, Utc};
use sqlx::{Row, SqlitePool};

/// Re-delegation counts per task and the per-company cap (migration 0061).
#[derive(Clone)]
pub struct DelegationRepo {
    pool: SqlitePool,
}

/// What is known about how a task has been passed around.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DelegationRecord {
    pub last_assignee: Option<EmployeeId>,
    pub redelegations: u32,
}

impl DelegationRepo {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    pub async fn get(&self, task: TaskId) -> Result<DelegationRecord, StorageError> {
        let row = sqlx::query(
            "SELECT last_assignee_id, redelegations FROM task_delegations WHERE task_id=?",
        )
        .bind(task.to_string())
        .fetch_optional(&self.pool)
        .await?;
        let Some(r) = row else {
            return Ok(DelegationRecord::default());
        };
        let count: i64 = r.try_get("redelegations")?;
        Ok(DelegationRecord {
            last_assignee: parse_opt_id(r.try_get("last_assignee_id")?, "employee")?,
            redelegations: u32::try_from(count)
                .map_err(|_| StorageError::Corrupt(format!("redelegations {count}")))?,
        })
    }

    pub async fn put(
        &self,
        task: TaskId,
        record: DelegationRecord,
        at: DateTime<Utc>,
    ) -> Result<(), StorageError> {
        sqlx::query(
            "INSERT INTO task_delegations (task_id, last_assignee_id, redelegations, updated_at)
             VALUES (?,?,?,?)
             ON CONFLICT(task_id) DO UPDATE SET last_assignee_id=excluded.last_assignee_id,
               redelegations=excluded.redelegations, updated_at=excluded.updated_at",
        )
        .bind(task.to_string())
        .bind(record.last_assignee.map(|e| e.to_string()))
        .bind(i64::from(record.redelegations))
        .bind(ts(at))
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn cap(&self, company: CompanyId) -> Result<Option<u32>, StorageError> {
        let row =
            sqlx::query("SELECT max_redelegations FROM task_delegation_policy WHERE company_id=?")
                .bind(company.to_string())
                .fetch_optional(&self.pool)
                .await?;
        row.map(|r| {
            let cap: i64 = r.try_get("max_redelegations")?;
            u32::try_from(cap)
                .map_err(|_| StorageError::Corrupt(format!("max_redelegations {cap}")))
        })
        .transpose()
    }

    pub async fn set_cap(
        &self,
        company: CompanyId,
        cap: Option<u32>,
        at: DateTime<Utc>,
    ) -> Result<(), StorageError> {
        match cap {
            Some(cap) => {
                sqlx::query(
                    "INSERT INTO task_delegation_policy (company_id, max_redelegations, updated_at)
                     VALUES (?,?,?)
                     ON CONFLICT(company_id) DO UPDATE SET max_redelegations=excluded.max_redelegations,
                       updated_at=excluded.updated_at",
                )
                .bind(company.to_string())
                .bind(i64::from(cap))
                .bind(ts(at))
                .execute(&self.pool)
                .await?;
            }
            None => {
                sqlx::query("DELETE FROM task_delegation_policy WHERE company_id=?")
                    .bind(company.to_string())
                    .execute(&self.pool)
                    .await?;
            }
        }
        Ok(())
    }
}
