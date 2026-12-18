//! Creating, listing and counting runs.

use super::*;

impl Store {
    // -- runs ---------------------------------------------------------------

    /// Record a new run if `guard` still holds. Returns false (and records
    /// nothing) when the guard fails: a duplicate event, a replayed webhook or
    /// a schedule occurrence that was already taken.
    pub async fn create_run(&self, run: &WorkflowRun, guard: &Guard) -> AutomationResult<bool> {
        let mut tx = aai_storage::begin_write(&self.pool).await?;
        let admitted = match guard {
            Guard::None => true,
            Guard::Event { event_id } => {
                sqlx::query("INSERT OR IGNORE INTO automation_event_dedup (workflow_id, event_id, seen_at) VALUES (?,?,?)")
                    .bind(run.workflow_id.to_string())
                    .bind(event_id)
                    .bind(ts(run.created_at))
                    .execute(&mut *tx)
                    .await?
                    .rows_affected()
                    > 0
            }
            Guard::Webhook { replay_key } => {
                sqlx::query("INSERT OR IGNORE INTO automation_webhook_seen (workflow_id, replay_key, seen_at) VALUES (?,?,?)")
                    .bind(run.workflow_id.to_string())
                    .bind(replay_key)
                    .bind(ts(run.created_at))
                    .execute(&mut *tx)
                    .await?
                    .rows_affected()
                    > 0
            }
            Guard::Schedule { expected, next, fired_at } => {
                sqlx::query("UPDATE automation_schedules SET next_fire_at=?, last_fired_at=?, updated_at=? WHERE workflow_id=? AND next_fire_at=?")
                    .bind(ts(*next))
                    .bind(ts(*fired_at))
                    .bind(ts(*fired_at))
                    .bind(run.workflow_id.to_string())
                    .bind(ts(*expected))
                    .execute(&mut *tx)
                    .await?
                    .rows_affected()
                    > 0
            }
        };
        if !admitted {
            tx.rollback().await?;
            return Ok(false);
        }
        sqlx::query(AssertSqlSafe(format!("INSERT INTO automation_runs ({RUN_COLS}, trigger_kind) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)")))
            .bind(run.id.to_string())
            .bind(run.workflow_id.to_string())
            .bind(i64::from(run.workflow_version))
            .bind(run.company.map(|c| c.to_string()))
            .bind(serde_json::to_string(&run.trigger)?)
            .bind(run.status.as_str())
            .bind(&run.current_step)
            .bind(opt_ts(run.wake_at))
            .bind(&run.error)
            .bind(&run.failed_step)
            .bind(i64::from(run.steps_started))
            .bind(i64::from(run.attempts))
            .bind(ts(run.created_at))
            .bind(opt_ts(run.started_at))
            .bind(opt_ts(run.finished_at))
            .bind(enum_str(&run.trigger.kind)?)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(true)
    }

    pub async fn get_run(&self, id: WorkflowRunId) -> AutomationResult<Option<WorkflowRun>> {
        let row = sqlx::query(AssertSqlSafe(format!(
            "SELECT {RUN_COLS} FROM automation_runs WHERE id=?"
        )))
        .bind(id.to_string())
        .fetch_optional(&self.pool)
        .await?;
        row.as_ref().map(run_from_row).transpose()
    }

    pub async fn list_runs(&self, filter: &RunFilter) -> AutomationResult<Page<WorkflowRun>> {
        let mut clauses = String::from(" WHERE 1=1");
        let mut binds: Vec<String> = Vec::new();
        if let Some(w) = filter.workflow {
            clauses.push_str(" AND workflow_id = ?");
            binds.push(w.to_string());
        }
        if let Some(c) = filter.company {
            clauses.push_str(" AND company_id = ?");
            binds.push(c.to_string());
        }
        if !filter.statuses.is_empty() {
            clauses.push_str(" AND status IN (");
            clauses.push_str(&vec!["?"; filter.statuses.len()].join(","));
            clauses.push(')');
            binds.extend(filter.statuses.iter().map(|s| s.as_str().to_string()));
        }
        if let Some(t) = filter.trigger {
            clauses.push_str(" AND trigger_kind = ?");
            binds.push(enum_str(&t)?);
        }
        if let Some(since) = filter.since {
            clauses.push_str(" AND created_at >= ?");
            binds.push(ts(since));
        }
        if let Some(until) = filter.until {
            clauses.push_str(" AND created_at < ?");
            binds.push(ts(until));
        }

        let mut count_q = sqlx::query_as::<_, (i64,)>(AssertSqlSafe(format!(
            "SELECT COUNT(*) FROM automation_runs{clauses}"
        )));
        for b in &binds {
            count_q = count_q.bind(b.clone());
        }
        let total = count(count_q.fetch_one(&self.pool).await?.0);

        let mut q = sqlx::query(AssertSqlSafe(format!(
            "SELECT {RUN_COLS} FROM automation_runs{clauses} ORDER BY created_at DESC, id DESC LIMIT ? OFFSET ?"
        )));
        for b in binds {
            q = q.bind(b);
        }
        let rows = q
            .bind(i64::from(filter.limit.clamp(1, 500)))
            .bind(i64::from(filter.offset))
            .fetch_all(&self.pool)
            .await?;
        Ok(Page {
            items: rows
                .iter()
                .map(run_from_row)
                .collect::<AutomationResult<_>>()?,
            total,
        })
    }

    pub async fn runs_with_status(&self, status: RunStatus) -> AutomationResult<Vec<WorkflowRun>> {
        let rows = sqlx::query(AssertSqlSafe(format!(
            "SELECT {RUN_COLS} FROM automation_runs WHERE status=? ORDER BY created_at, id"
        )))
        .bind(status.as_str())
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(run_from_row).collect()
    }

    /// Runs the scheduler should look at now: queued ones, and sleeping or
    /// waiting ones whose wake time has passed. Oldest first.
    pub async fn due_runs(&self, now: DateTime<Utc>) -> AutomationResult<Vec<WorkflowRunId>> {
        let rows = sqlx::query(
            "SELECT id FROM automation_runs
             WHERE status = 'queued'
                OR (status IN ('sleeping','waiting_event','waiting_approval') AND wake_at IS NOT NULL AND wake_at <= ?)
             ORDER BY created_at, id",
        )
        .bind(ts(now))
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

    /// Earliest wake time among sleeping or waiting runs.
    pub async fn next_wake(&self) -> AutomationResult<Option<DateTime<Utc>>> {
        let row: (Option<String>,) =
            sqlx::query_as("SELECT MIN(wake_at) FROM automation_runs WHERE status IN ('sleeping','waiting_event','waiting_approval') AND wake_at IS NOT NULL")
                .fetch_one(&self.pool)
                .await?;
        parse_opt_ts(row.0)
    }

    /// Runs of a workflow created at or after `since`.
    pub async fn count_runs_since(
        &self,
        workflow: WorkflowId,
        since: DateTime<Utc>,
    ) -> AutomationResult<u64> {
        let row: (i64,) = sqlx::query_as(
            "SELECT COUNT(*) FROM automation_runs WHERE workflow_id=? AND created_at >= ?",
        )
        .bind(workflow.to_string())
        .bind(ts(since))
        .fetch_one(&self.pool)
        .await?;
        Ok(count(row.0))
    }

    /// Unfinished runs of a workflow (queued ones included).
    pub async fn count_unfinished(&self, workflow: WorkflowId) -> AutomationResult<u64> {
        let row: (i64,) = sqlx::query_as(AssertSqlSafe(format!(
            "SELECT COUNT(*) FROM automation_runs WHERE workflow_id=? AND status NOT IN {TERMINAL}"
        )))
        .bind(workflow.to_string())
        .fetch_one(&self.pool)
        .await?;
        Ok(count(row.0))
    }

    /// Whether an earlier-accepted run of the workflow is still unfinished
    /// (in progress, or queued ahead of `run`).
    pub async fn has_run_ahead(
        &self,
        workflow: WorkflowId,
        run: &WorkflowRun,
    ) -> AutomationResult<bool> {
        let row: (i64,) = sqlx::query_as(AssertSqlSafe(format!(
            "SELECT COUNT(*) FROM automation_runs WHERE workflow_id=? AND id <> ? AND status NOT IN {TERMINAL}
             AND (status <> 'queued' OR created_at < ? OR (created_at = ? AND id < ?))"
        )))
        .bind(workflow.to_string())
        .bind(run.id.to_string())
        .bind(ts(run.created_at))
        .bind(ts(run.created_at))
        .bind(run.id.to_string())
        .fetch_one(&self.pool)
        .await?;
        Ok(row.0 > 0)
    }

    /// Whether any of `candidates` is the id of a run of this workflow.
    pub async fn any_run_of(
        &self,
        workflow: WorkflowId,
        candidates: &[String],
    ) -> AutomationResult<bool> {
        if candidates.is_empty() {
            return Ok(false);
        }
        let placeholders = vec!["?"; candidates.len()].join(",");
        let mut q = sqlx::query_as::<_, (i64,)>(AssertSqlSafe(format!(
            "SELECT COUNT(*) FROM automation_runs WHERE workflow_id=? AND id IN ({placeholders})"
        )))
        .bind(workflow.to_string());
        for c in candidates {
            q = q.bind(c.clone());
        }
        Ok(q.fetch_one(&self.pool).await?.0 > 0)
    }
}
