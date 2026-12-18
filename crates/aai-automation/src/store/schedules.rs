//! Schedule rows.

use super::*;

impl Store {
    // -- schedules ----------------------------------------------------------

    pub async fn set_schedule(
        &self,
        id: WorkflowId,
        next: DateTime<Utc>,
        at: DateTime<Utc>,
    ) -> AutomationResult<()> {
        sqlx::query(
            "INSERT INTO automation_schedules (workflow_id, next_fire_at, updated_at) VALUES (?,?,?)
             ON CONFLICT(workflow_id) DO UPDATE SET next_fire_at = excluded.next_fire_at, updated_at = excluded.updated_at",
        )
        .bind(id.to_string())
        .bind(ts(next))
        .bind(ts(at))
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn delete_schedule(&self, id: WorkflowId) -> AutomationResult<()> {
        sqlx::query("DELETE FROM automation_schedules WHERE workflow_id=?")
            .bind(id.to_string())
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// `(next_fire_at, last_fired_at)` of a workflow's schedule.
    pub async fn get_schedule(
        &self,
        id: WorkflowId,
    ) -> AutomationResult<Option<(DateTime<Utc>, Option<DateTime<Utc>>)>> {
        let row = sqlx::query(
            "SELECT next_fire_at, last_fired_at FROM automation_schedules WHERE workflow_id=?",
        )
        .bind(id.to_string())
        .fetch_optional(&self.pool)
        .await?;
        row.map(|r| {
            Ok((
                parse_ts(r.get("next_fire_at"))?,
                parse_opt_ts(r.get("last_fired_at"))?,
            ))
        })
        .transpose()
    }

    /// Schedules of enabled workflows whose fire time has come.
    pub async fn due_schedules(
        &self,
        now: DateTime<Utc>,
    ) -> AutomationResult<Vec<(WorkflowId, DateTime<Utc>)>> {
        let rows = sqlx::query(
            "SELECT s.workflow_id, s.next_fire_at FROM automation_schedules s
             JOIN automation_workflows w ON w.id = s.workflow_id
             WHERE s.next_fire_at <= ? AND w.enabled = 1 AND w.deleted_at IS NULL AND w.trigger_kind = 'schedule'
             ORDER BY s.next_fire_at, s.workflow_id",
        )
        .bind(ts(now))
        .fetch_all(&self.pool)
        .await?;
        rows.iter()
            .map(|r| {
                let id: String = r.get("workflow_id");
                Ok((
                    id.parse()
                        .map_err(|_| AutomationError::Corrupt(format!("workflow id {id}")))?,
                    parse_ts(r.get("next_fire_at"))?,
                ))
            })
            .collect()
    }

    /// Move a schedule cursor without recording a run. False if someone else moved it first.
    pub async fn advance_schedule(
        &self,
        id: WorkflowId,
        expected: DateTime<Utc>,
        next: DateTime<Utc>,
        at: DateTime<Utc>,
    ) -> AutomationResult<bool> {
        let r = sqlx::query("UPDATE automation_schedules SET next_fire_at=?, updated_at=? WHERE workflow_id=? AND next_fire_at=?")
            .bind(ts(next))
            .bind(ts(at))
            .bind(id.to_string())
            .bind(ts(expected))
            .execute(&self.pool)
            .await?;
        Ok(r.rows_affected() > 0)
    }

    /// Earliest pending schedule fire among enabled workflows.
    pub async fn next_schedule_time(&self) -> AutomationResult<Option<DateTime<Utc>>> {
        let row: (Option<String>,) = sqlx::query_as(
            "SELECT MIN(s.next_fire_at) FROM automation_schedules s JOIN automation_workflows w ON w.id = s.workflow_id
             WHERE w.enabled = 1 AND w.deleted_at IS NULL",
        )
        .fetch_one(&self.pool)
        .await?;
        parse_opt_ts(row.0)
    }
}
