//! Board ranks: reading, renumbering and setting them.

use super::*;

impl TaskRepo {
    /// The highest rank in the company (0 when it has no tasks).
    pub async fn max_rank(&self, company: CompanyId) -> Result<i64, StorageError> {
        let (max,): (i64,) =
            sqlx::query_as("SELECT COALESCE(MAX(rank), 0) FROM tasks WHERE company_id = ?")
                .bind(company.to_string())
                .fetch_one(&self.pool)
                .await?;
        Ok(max)
    }

    /// The lowest rank in the company (0 when it has no tasks).
    pub async fn min_rank(&self, company: CompanyId) -> Result<i64, StorageError> {
        let (min,): (i64,) =
            sqlx::query_as("SELECT COALESCE(MIN(rank), 0) FROM tasks WHERE company_id = ?")
                .bind(company.to_string())
                .fetch_one(&self.pool)
                .await?;
        Ok(min)
    }

    /// The closest rank below (`below = true`) or above `rank` among the
    /// company's other tasks.
    pub async fn neighbour_rank(
        &self,
        company: CompanyId,
        rank: i64,
        below: bool,
        excluding: TaskId,
    ) -> Result<Option<i64>, StorageError> {
        let sql = if below {
            "SELECT MAX(rank) FROM tasks WHERE company_id = ? AND rank < ? AND id <> ?"
        } else {
            "SELECT MIN(rank) FROM tasks WHERE company_id = ? AND rank > ? AND id <> ?"
        };
        let (found,): (Option<i64>,) = sqlx::query_as(sql)
            .bind(company.to_string())
            .bind(rank)
            .bind(excluding.to_string())
            .fetch_one(&self.pool)
            .await?;
        Ok(found)
    }

    /// Whether two tasks of the company share a rank (possible only for rows
    /// that predate ranking), which would make "between" ambiguous.
    pub async fn has_rank_ties(&self, company: CompanyId) -> Result<bool, StorageError> {
        let (ties,): (i64,) = sqlx::query_as(
            "SELECT COUNT(*) - COUNT(DISTINCT rank) FROM tasks WHERE company_id = ?",
        )
        .bind(company.to_string())
        .fetch_one(&self.pool)
        .await?;
        Ok(ties > 0)
    }

    /// Respace the company's ranks to multiples of [`RANK_STEP`], keeping the order.
    ///
    /// One `UPDATE ... FROM` statement: it reads the order and writes every
    /// rank under a single write lock, so there is no read-then-write
    /// transaction to upgrade (and lose to another writer) and no
    /// statement per task.
    pub async fn renumber_ranks(&self, company: CompanyId) -> Result<(), StorageError> {
        sqlx::query(
            "UPDATE tasks SET rank = ordered.n * ?2 \
             FROM (SELECT id, ROW_NUMBER() OVER (ORDER BY rank, created_at, id) AS n \
                   FROM tasks WHERE company_id = ?1) AS ordered \
             WHERE tasks.id = ordered.id",
        )
        .bind(company.to_string())
        .bind(RANK_STEP)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Set one task's rank. Returns whether the task existed.
    pub async fn set_rank(&self, task: TaskId, rank: i64) -> Result<bool, StorageError> {
        let r = sqlx::query("UPDATE tasks SET rank = ? WHERE id = ?")
            .bind(rank)
            .bind(task.to_string())
            .execute(&self.pool)
            .await?;
        Ok(r.rows_affected() > 0)
    }

    /// Detach every task from a custom board column (before it is deleted or remapped).
    pub async fn clear_custom_status(
        &self,
        custom: crate::ids::CustomStatusId,
    ) -> Result<u64, StorageError> {
        let r = sqlx::query("UPDATE tasks SET custom_status_id = NULL WHERE custom_status_id = ?")
            .bind(custom.to_string())
            .execute(&self.pool)
            .await?;
        Ok(r.rows_affected())
    }
}
