//! Saving runs and steps, cancellation, stats and de-duplication pruning.

use super::*;

impl Store {
    /// Persist a run's mutable state. Finished runs are immutable: returns
    /// false, changing nothing, when the stored run is already terminal
    /// (e.g. it was cancelled while a step was executing).
    pub async fn save_run(&self, run: &WorkflowRun) -> AutomationResult<bool> {
        let mut conn = self.pool.acquire().await?;
        update_run(&mut conn, run).await
    }

    pub async fn save_step(&self, step: &StepRun) -> AutomationResult<()> {
        let mut conn = self.pool.acquire().await?;
        upsert_step(&mut conn, step).await
    }

    /// Persist a step record and its run atomically. The step is recorded even
    /// when the run turned out to be finished already (what the step did is
    /// history either way); the return value says whether the run was updated.
    pub async fn save_run_and_step(
        &self,
        run: &WorkflowRun,
        step: &StepRun,
    ) -> AutomationResult<bool> {
        let mut tx = aai_storage::begin_write(&self.pool).await?;
        upsert_step(&mut tx, step).await?;
        let updated = update_run(&mut tx, run).await?;
        tx.commit().await?;
        Ok(updated)
    }

    pub async fn get_step(
        &self,
        run: WorkflowRunId,
        step_id: &str,
    ) -> AutomationResult<Option<StepRun>> {
        let row = sqlx::query(AssertSqlSafe(format!(
            "SELECT {STEP_COLS} FROM automation_step_runs WHERE run_id=? AND step_id=?"
        )))
        .bind(run.to_string())
        .bind(step_id)
        .fetch_optional(&self.pool)
        .await?;
        row.as_ref().map(step_from_row).transpose()
    }

    /// The records of the step `step_id` in each of these runs, where there is one.
    pub async fn steps_named(
        &self,
        runs: &[WorkflowRunId],
        step_id: &str,
    ) -> AutomationResult<Vec<StepRun>> {
        let mut out = Vec::new();
        for chunk in runs.chunks(200) {
            let marks = vec!["?"; chunk.len()].join(",");
            let mut query = sqlx::query(AssertSqlSafe(format!(
                "SELECT {STEP_COLS} FROM automation_step_runs WHERE step_id=? AND run_id IN ({marks})"
            )))
            .bind(step_id);
            for run in chunk {
                query = query.bind(run.to_string());
            }
            for row in query.fetch_all(&self.pool).await? {
                out.push(step_from_row(&row)?);
            }
        }
        Ok(out)
    }

    /// Step records of a run in execution order.
    pub async fn steps_of(&self, run: WorkflowRunId) -> AutomationResult<Vec<StepRun>> {
        let rows = sqlx::query(AssertSqlSafe(format!(
            "SELECT {STEP_COLS} FROM automation_step_runs WHERE run_id=? ORDER BY seq, step_id"
        )))
        .bind(run.to_string())
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(step_from_row).collect()
    }

    /// Mark an unfinished run cancelled. False if it had already finished.
    pub async fn cancel_run(
        &self,
        id: WorkflowRunId,
        reason: &str,
        at: DateTime<Utc>,
    ) -> AutomationResult<bool> {
        let r = sqlx::query(AssertSqlSafe(format!(
            "UPDATE automation_runs SET status='cancelled', error=?, wake_at=NULL, finished_at=? WHERE id=? AND status NOT IN {TERMINAL}"
        )))
        .bind(reason)
        .bind(ts(at))
        .bind(id.to_string())
        .execute(&self.pool)
        .await?;
        Ok(r.rows_affected() > 0)
    }

    /// Ids of a workflow's unfinished runs.
    pub async fn unfinished_runs_of(
        &self,
        workflow: WorkflowId,
    ) -> AutomationResult<Vec<WorkflowRunId>> {
        let rows = sqlx::query(AssertSqlSafe(format!(
            "SELECT id FROM automation_runs WHERE workflow_id=? AND status NOT IN {TERMINAL}"
        )))
        .bind(workflow.to_string())
        .fetch_all(&self.pool)
        .await?;
        rows.iter()
            .map(|r| {
                let id: String = r.get("id");
                id.parse()
                    .map_err(|_| AutomationError::Corrupt(format!("run id {id}")))
            })
            .collect()
    }

    pub async fn stats(&self, workflow: WorkflowId) -> AutomationResult<WorkflowStats> {
        let rows = sqlx::query(
            "SELECT status, COUNT(*) AS n FROM automation_runs WHERE workflow_id=? GROUP BY status",
        )
        .bind(workflow.to_string())
        .fetch_all(&self.pool)
        .await?;
        let mut by_status: BTreeMap<RunStatus, u64> =
            RunStatus::ALL.iter().map(|s| (*s, 0)).collect();
        for r in &rows {
            by_status.insert(enum_parse(r.get("status"))?, count(r.get("n")));
        }
        let avg: (Option<f64>,) = sqlx::query_as(
            "SELECT AVG((julianday(finished_at) - julianday(started_at)) * 86400000.0) FROM automation_runs
             WHERE workflow_id=? AND started_at IS NOT NULL AND finished_at IS NOT NULL",
        )
        .bind(workflow.to_string())
        .fetch_one(&self.pool)
        .await?;
        let last = sqlx::query("SELECT status, created_at FROM automation_runs WHERE workflow_id=? ORDER BY created_at DESC, id DESC LIMIT 1")
            .bind(workflow.to_string())
            .fetch_optional(&self.pool)
            .await?;
        let (last_run_at, last_status) = match last {
            Some(r) => (
                Some(parse_ts(r.get("created_at"))?),
                Some(enum_parse(r.get("status"))?),
            ),
            None => (None, None),
        };
        Ok(WorkflowStats {
            workflow_id: workflow,
            total: by_status.values().sum(),
            by_status,
            average_duration_ms: avg.0,
            last_run_at,
            last_status,
        })
    }

    /// Forget de-duplication records older than `before`. Returns rows removed.
    pub async fn prune_dedup(&self, before: DateTime<Utc>) -> AutomationResult<u64> {
        let a = sqlx::query("DELETE FROM automation_event_dedup WHERE seen_at < ?")
            .bind(ts(before))
            .execute(&self.pool)
            .await?;
        let b = sqlx::query("DELETE FROM automation_webhook_seen WHERE seen_at < ?")
            .bind(ts(before))
            .execute(&self.pool)
            .await?;
        Ok(a.rows_affected() + b.rows_affected())
    }
}
