//! SQL for the automation tables (migration `0014_automation.sql`).
//!
//! All statements are literals or assembled from the constants in this file;
//! values always travel as bind parameters.

use crate::error::{AutomationError, AutomationResult};
use crate::ids::{WorkflowId, WorkflowRunId};
use crate::model::{RunStatus, StepRun, TriggerKind, Workflow, WorkflowRun};
use aai_core::id::CompanyId;
use aai_storage::{parse_ts, ts};
use chrono::{DateTime, Utc};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use sqlx::sqlite::SqliteRow;
use sqlx::{AssertSqlSafe, Row, SqliteConnection, SqlitePool};
use std::collections::BTreeMap;

mod rows;
mod runs;
mod schedules;
mod steps;
use rows::*;

const WORKFLOW_COLS: &str = "id, enabled, version, definition, created_at, updated_at";
const RUN_COLS: &str = "id, workflow_id, workflow_version, company_id, trigger, status, current_step, wake_at, error, failed_step, \
                        steps_started, attempts, created_at, started_at, finished_at";
const STEP_COLS: &str = "run_id, step_id, seq, status, attempts, interruptions, input, output, error, approval, wake_at, started_at, finished_at";
const TERMINAL: &str = "('succeeded','succeeded_silently','failed','cancelled')";

/// Filters for listing workflows. Unset fields do not restrict.
#[derive(Debug, Clone, Default)]
pub struct WorkflowFilter {
    pub company: Option<CompanyId>,
    pub enabled: Option<bool>,
    pub trigger: Option<TriggerKind>,
}

/// Filters and paging for listing runs. Unset fields do not restrict.
#[derive(Debug, Clone)]
pub struct RunFilter {
    pub workflow: Option<WorkflowId>,
    pub company: Option<CompanyId>,
    /// Empty means any status.
    pub statuses: Vec<RunStatus>,
    pub trigger: Option<TriggerKind>,
    /// Runs created at or after this time.
    pub since: Option<DateTime<Utc>>,
    /// Runs created before this time.
    pub until: Option<DateTime<Utc>>,
    /// Page size, 1..=500.
    pub limit: u32,
    pub offset: u32,
}

impl Default for RunFilter {
    fn default() -> Self {
        Self {
            workflow: None,
            company: None,
            statuses: Vec::new(),
            trigger: None,
            since: None,
            until: None,
            limit: 50,
            offset: 0,
        }
    }
}

/// One page of results plus the total number of matches.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Page<T> {
    pub items: Vec<T>,
    pub total: u64,
}

/// Statistics over a workflow's stored runs.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct WorkflowStats {
    pub workflow_id: WorkflowId,
    pub total: u64,
    /// Every status is present, with 0 where there are no runs.
    pub by_status: BTreeMap<RunStatus, u64>,
    /// Mean wall-clock duration of finished runs.
    pub average_duration_ms: Option<f64>,
    pub last_run_at: Option<DateTime<Utc>>,
    pub last_status: Option<RunStatus>,
}

/// A condition that must still hold, inside the same transaction, for a new run to be recorded.
pub(crate) enum Guard {
    None,
    /// This event has not triggered this workflow before.
    Event {
        event_id: String,
    },
    /// This webhook request has not been accepted before.
    Webhook {
        replay_key: String,
    },
    /// The schedule cursor is still where the scheduler read it.
    Schedule {
        expected: DateTime<Utc>,
        next: DateTime<Utc>,
        fired_at: DateTime<Utc>,
    },
}

#[derive(Clone)]
pub(crate) struct Store {
    pool: SqlitePool,
}

impl Store {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    // -- workflows ----------------------------------------------------------

    /// Insert a new workflow with its first version.
    pub async fn insert_workflow(&self, wf: &Workflow) -> AutomationResult<()> {
        let definition = serde_json::to_string(wf)?;
        let mut tx = aai_storage::begin_write(&self.pool).await?;
        sqlx::query(
            "INSERT INTO automation_workflows (id, company_id, name, enabled, trigger_kind, webhook_token, version, definition, created_at, updated_at)
             VALUES (?,?,?,?,?,?,?,?,?,?)",
        )
        .bind(wf.id.to_string())
        .bind(wf.spec.company.map(|c| c.to_string()))
        .bind(&wf.spec.name)
        .bind(wf.spec.enabled)
        .bind(enum_str(&wf.spec.trigger.kind())?)
        .bind(webhook_token(wf))
        .bind(i64::from(wf.version))
        .bind(&definition)
        .bind(ts(wf.created_at))
        .bind(ts(wf.updated_at))
        .execute(&mut *tx)
        .await?;
        insert_version(&mut tx, wf, &definition).await?;
        tx.commit().await?;
        Ok(())
    }

    /// Store a new version of an existing workflow, if it is still as `was`.
    ///
    /// With `Some`, `baseline` is what its pre-check starts from, saved in the
    /// same transaction (how earlier checks went is forgotten).
    pub async fn update_workflow(
        &self,
        was: &Workflow,
        wf: &Workflow,
        baseline: Option<Option<&Value>>,
    ) -> AutomationResult<()> {
        let definition = serde_json::to_string(wf)?;
        let mut tx = aai_storage::begin_write(&self.pool).await?;
        let r = sqlx::query(
            "UPDATE automation_workflows SET company_id=?, name=?, enabled=?, trigger_kind=?, webhook_token=?, version=?, definition=?, updated_at=?
             WHERE id=? AND deleted_at IS NULL AND version=? AND enabled=?",
        )
        .bind(wf.spec.company.map(|c| c.to_string()))
        .bind(&wf.spec.name)
        .bind(wf.spec.enabled)
        .bind(enum_str(&wf.spec.trigger.kind())?)
        .bind(webhook_token(wf))
        .bind(i64::from(wf.version))
        .bind(&definition)
        .bind(ts(wf.updated_at))
        .bind(wf.id.to_string())
        .bind(i64::from(was.version))
        .bind(was.spec.enabled)
        .execute(&mut *tx)
        .await?;
        if r.rows_affected() == 0 {
            return Err(AutomationError::Conflict(
                "the automation was changed in the meantime; open it again and retry".into(),
            ));
        }
        insert_version(&mut tx, wf, &definition).await?;
        if let Some(cursor) = baseline {
            crate::gate_store::reset_check(&mut tx, wf.id, cursor, wf.updated_at).await?;
        }
        tx.commit().await?;
        Ok(())
    }

    pub async fn set_enabled(
        &self,
        id: WorkflowId,
        enabled: bool,
        at: DateTime<Utc>,
    ) -> AutomationResult<bool> {
        let r = sqlx::query("UPDATE automation_workflows SET enabled=?, updated_at=? WHERE id=? AND deleted_at IS NULL")
            .bind(enabled)
            .bind(ts(at))
            .bind(id.to_string())
            .execute(&self.pool)
            .await?;
        Ok(r.rows_affected() > 0)
    }

    /// Hide the workflow, free its webhook token and drop its schedule. History stays.
    pub async fn soft_delete(&self, id: WorkflowId, at: DateTime<Utc>) -> AutomationResult<bool> {
        let mut tx = aai_storage::begin_write(&self.pool).await?;
        let r = sqlx::query("UPDATE automation_workflows SET deleted_at=?, enabled=0, webhook_token=NULL, updated_at=? WHERE id=? AND deleted_at IS NULL")
            .bind(ts(at))
            .bind(ts(at))
            .bind(id.to_string())
            .execute(&mut *tx)
            .await?;
        sqlx::query("DELETE FROM automation_schedules WHERE workflow_id=?")
            .bind(id.to_string())
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(r.rows_affected() > 0)
    }

    pub async fn get_workflow(&self, id: WorkflowId) -> AutomationResult<Option<Workflow>> {
        let row = sqlx::query(AssertSqlSafe(format!(
            "SELECT {WORKFLOW_COLS} FROM automation_workflows WHERE id=? AND deleted_at IS NULL"
        )))
        .bind(id.to_string())
        .fetch_optional(&self.pool)
        .await?;
        row.as_ref().map(workflow_from_row).transpose()
    }

    /// A specific stored version, including versions of deleted workflows.
    pub async fn get_version(
        &self,
        id: WorkflowId,
        version: u32,
    ) -> AutomationResult<Option<Workflow>> {
        let row = sqlx::query(
            "SELECT definition FROM automation_workflow_versions WHERE workflow_id=? AND version=?",
        )
        .bind(id.to_string())
        .bind(i64::from(version))
        .fetch_optional(&self.pool)
        .await?;
        Ok(row
            .map(|r| serde_json::from_str(r.get("definition")))
            .transpose()?)
    }

    /// All stored versions, oldest first.
    pub async fn list_versions(&self, id: WorkflowId) -> AutomationResult<Vec<Workflow>> {
        let rows = sqlx::query("SELECT definition FROM automation_workflow_versions WHERE workflow_id=? ORDER BY version")
            .bind(id.to_string())
            .fetch_all(&self.pool)
            .await?;
        rows.iter()
            .map(|r| Ok(serde_json::from_str(r.get("definition"))?))
            .collect()
    }

    pub async fn list_workflows(&self, filter: &WorkflowFilter) -> AutomationResult<Vec<Workflow>> {
        let mut sql =
            format!("SELECT {WORKFLOW_COLS} FROM automation_workflows WHERE deleted_at IS NULL");
        let mut binds: Vec<String> = Vec::new();
        if let Some(c) = filter.company {
            sql.push_str(" AND company_id = ?");
            binds.push(c.to_string());
        }
        if let Some(e) = filter.enabled {
            sql.push_str(if e {
                " AND enabled = 1"
            } else {
                " AND enabled = 0"
            });
        }
        if let Some(t) = filter.trigger {
            sql.push_str(" AND trigger_kind = ?");
            binds.push(enum_str(&t)?);
        }
        sql.push_str(" ORDER BY name COLLATE NOCASE, id");
        let mut q = sqlx::query(AssertSqlSafe(sql));
        for b in binds {
            q = q.bind(b);
        }
        q.fetch_all(&self.pool)
            .await?
            .iter()
            .map(workflow_from_row)
            .collect()
    }

    /// Whether another live workflow already uses this webhook token.
    pub async fn token_in_use(
        &self,
        token: &str,
        except: Option<WorkflowId>,
    ) -> AutomationResult<bool> {
        let row = sqlx::query("SELECT id FROM automation_workflows WHERE webhook_token=?")
            .bind(token)
            .fetch_optional(&self.pool)
            .await?;
        Ok(row.is_some_and(|r| Some(r.get::<String, _>("id")) != except.map(|e| e.to_string())))
    }
}
