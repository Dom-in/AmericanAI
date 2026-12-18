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
use sqlx::sqlite::SqliteRow;
use sqlx::{AssertSqlSafe, Row, SqliteConnection, SqlitePool};
use std::collections::BTreeMap;

const WORKFLOW_COLS: &str = "id, enabled, version, definition, created_at, updated_at";
const RUN_COLS: &str = "id, workflow_id, workflow_version, company_id, trigger, status, current_step, wake_at, error, failed_step, \
                        steps_started, attempts, created_at, started_at, finished_at";
const STEP_COLS: &str = "run_id, step_id, seq, status, attempts, interruptions, input, output, error, approval, wake_at, started_at, finished_at";
const TERMINAL: &str = "('succeeded','succeeded_silently','failed','cancelled')";

fn enum_str<T: Serialize>(v: &T) -> AutomationResult<String> {
    match serde_json::to_value(v)? {
        serde_json::Value::String(s) => Ok(s),
        other => Err(AutomationError::Corrupt(format!(
            "expected a string-valued enum, got {other}"
        ))),
    }
}

fn enum_parse<T: DeserializeOwned>(s: String) -> AutomationResult<T> {
    Ok(serde_json::from_value(serde_json::Value::String(s))?)
}

fn opt_ts(t: Option<DateTime<Utc>>) -> Option<String> {
    t.map(ts)
}

fn parse_opt_ts(s: Option<String>) -> AutomationResult<Option<DateTime<Utc>>> {
    Ok(s.as_deref().map(parse_ts).transpose()?)
}

fn opt_json<T: Serialize>(v: &Option<T>) -> AutomationResult<Option<String>> {
    Ok(v.as_ref().map(serde_json::to_string).transpose()?)
}

fn parse_opt_json<T: DeserializeOwned>(s: Option<String>) -> AutomationResult<Option<T>> {
    Ok(s.as_deref().map(serde_json::from_str).transpose()?)
}

fn count(n: i64) -> u64 {
    u64::try_from(n).unwrap_or(0)
}

fn small(n: i64) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

fn workflow_from_row(r: &SqliteRow) -> AutomationResult<Workflow> {
    let mut wf: Workflow = serde_json::from_str(r.get("definition"))?;
    // The columns are authoritative for what changes without a new version.
    wf.spec.enabled = r.get("enabled");
    wf.updated_at = parse_ts(r.get("updated_at"))?;
    Ok(wf)
}

fn run_from_row(r: &SqliteRow) -> AutomationResult<WorkflowRun> {
    let id: String = r.get("id");
    let workflow_id: String = r.get("workflow_id");
    let company: Option<String> = r.get("company_id");
    Ok(WorkflowRun {
        id: id
            .parse()
            .map_err(|_| AutomationError::Corrupt(format!("run id {id}")))?,
        workflow_id: workflow_id
            .parse()
            .map_err(|_| AutomationError::Corrupt(format!("workflow id {workflow_id}")))?,
        workflow_version: small(r.get("workflow_version")),
        company: company
            .map(|c| {
                c.parse::<CompanyId>()
                    .map_err(|_| AutomationError::Corrupt(format!("company id {c}")))
            })
            .transpose()?,
        trigger: serde_json::from_str(r.get("trigger"))?,
        status: enum_parse(r.get("status"))?,
        current_step: r.get("current_step"),
        wake_at: parse_opt_ts(r.get("wake_at"))?,
        error: r.get("error"),
        failed_step: r.get("failed_step"),
        steps_started: small(r.get("steps_started")),
        attempts: small(r.get("attempts")),
        created_at: parse_ts(r.get("created_at"))?,
        started_at: parse_opt_ts(r.get("started_at"))?,
        finished_at: parse_opt_ts(r.get("finished_at"))?,
    })
}

fn step_from_row(r: &SqliteRow) -> AutomationResult<StepRun> {
    let run_id: String = r.get("run_id");
    Ok(StepRun {
        run_id: run_id
            .parse()
            .map_err(|_| AutomationError::Corrupt(format!("run id {run_id}")))?,
        step_id: r.get("step_id"),
        seq: small(r.get("seq")),
        status: enum_parse(r.get("status"))?,
        attempts: small(r.get("attempts")),
        interruptions: small(r.get("interruptions")),
        input: parse_opt_json(r.get("input"))?,
        output: parse_opt_json(r.get("output"))?,
        error: r.get("error"),
        approval: parse_opt_json(r.get("approval"))?,
        wake_at: parse_opt_ts(r.get("wake_at"))?,
        started_at: parse_ts(r.get("started_at"))?,
        finished_at: parse_opt_ts(r.get("finished_at"))?,
    })
}

fn webhook_token(wf: &Workflow) -> Option<&str> {
    match &wf.spec.trigger {
        crate::model::Trigger::Webhook { token, .. } => Some(token.as_str()),
        _ => None,
    }
}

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
        let mut tx = self.pool.begin().await?;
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

    /// Store a new version of an existing workflow.
    pub async fn update_workflow(&self, wf: &Workflow) -> AutomationResult<()> {
        let definition = serde_json::to_string(wf)?;
        let mut tx = self.pool.begin().await?;
        sqlx::query(
            "UPDATE automation_workflows SET company_id=?, name=?, enabled=?, trigger_kind=?, webhook_token=?, version=?, definition=?, updated_at=?
             WHERE id=? AND deleted_at IS NULL",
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
        .execute(&mut *tx)
        .await?;
        insert_version(&mut tx, wf, &definition).await?;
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
        let mut tx = self.pool.begin().await?;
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

    // -- runs ---------------------------------------------------------------

    /// Record a new run if `guard` still holds. Returns false (and records
    /// nothing) when the guard fails: a duplicate event, a replayed webhook or
    /// a schedule occurrence that was already taken.
    pub async fn create_run(&self, run: &WorkflowRun, guard: &Guard) -> AutomationResult<bool> {
        let mut tx = self.pool.begin().await?;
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
        let mut tx = self.pool.begin().await?;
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

async fn insert_version(
    conn: &mut SqliteConnection,
    wf: &Workflow,
    definition: &str,
) -> AutomationResult<()> {
    sqlx::query("INSERT INTO automation_workflow_versions (workflow_id, version, definition, created_at) VALUES (?,?,?,?)")
        .bind(wf.id.to_string())
        .bind(i64::from(wf.version))
        .bind(definition)
        .bind(ts(wf.updated_at))
        .execute(conn)
        .await?;
    Ok(())
}

async fn update_run(conn: &mut SqliteConnection, run: &WorkflowRun) -> AutomationResult<bool> {
    let r = sqlx::query(AssertSqlSafe(format!(
        "UPDATE automation_runs SET status=?, current_step=?, wake_at=?, error=?, failed_step=?, steps_started=?, attempts=?, started_at=?, finished_at=?
         WHERE id=? AND status NOT IN {TERMINAL}"
    )))
    .bind(run.status.as_str())
    .bind(&run.current_step)
    .bind(opt_ts(run.wake_at))
    .bind(&run.error)
    .bind(&run.failed_step)
    .bind(i64::from(run.steps_started))
    .bind(i64::from(run.attempts))
    .bind(opt_ts(run.started_at))
    .bind(opt_ts(run.finished_at))
    .bind(run.id.to_string())
    .execute(conn)
    .await?;
    Ok(r.rows_affected() > 0)
}

async fn upsert_step(conn: &mut SqliteConnection, step: &StepRun) -> AutomationResult<()> {
    sqlx::query(AssertSqlSafe(format!(
        "INSERT INTO automation_step_runs ({STEP_COLS}) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?)
         ON CONFLICT(run_id, step_id) DO UPDATE SET status=excluded.status, attempts=excluded.attempts, interruptions=excluded.interruptions,
             input=excluded.input, output=excluded.output, error=excluded.error, approval=excluded.approval, wake_at=excluded.wake_at,
             started_at=excluded.started_at, finished_at=excluded.finished_at"
    )))
    .bind(step.run_id.to_string())
    .bind(&step.step_id)
    .bind(i64::from(step.seq))
    .bind(enum_str(&step.status)?)
    .bind(i64::from(step.attempts))
    .bind(i64::from(step.interruptions))
    .bind(opt_json(&step.input)?)
    .bind(opt_json(&step.output)?)
    .bind(&step.error)
    .bind(opt_json(&step.approval)?)
    .bind(opt_ts(step.wake_at))
    .bind(ts(step.started_at))
    .bind(opt_ts(step.finished_at))
    .execute(conn)
    .await?;
    Ok(())
}
