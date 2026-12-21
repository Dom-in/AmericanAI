//! Rows of `outcome_jobs` and `outcome_check_ins`, and the figures read
//! from the task tree of a job.

use aai_core::id::{CompanyId, EmployeeId, RunId, TaskId};
use aai_core::{CoreError, CoreResult};
use aai_storage::sqlx::{self, Row, SqlitePool, sqlite::SqliteRow};
use aai_storage::{parse_ts, ts};
use aai_tools::GrantAction;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// How far up the parent chain a subtask's job is looked for.
const MAX_DEPTH: i64 = 64;

/// Where a job is. `Draft` has started nothing and spends nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OutcomeStatus {
    Draft,
    Active,
    Paused,
    Done,
    Stopped,
}

impl OutcomeStatus {
    const ALL: [Self; 5] = [
        Self::Draft,
        Self::Active,
        Self::Paused,
        Self::Done,
        Self::Stopped,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Draft => "draft",
            Self::Active => "active",
            Self::Paused => "paused",
            Self::Done => "done",
            Self::Stopped => "stopped",
        }
    }
}

/// One job, as stored.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct OutcomeJob {
    pub id: String,
    pub company_id: CompanyId,
    pub employee_id: EmployeeId,
    pub result: String,
    pub details: String,
    /// The proof of done: each needs passing evidence on the job's task.
    pub criteria: Vec<String>,
    pub deadline: DateTime<Utc>,
    /// The most the job may spend, in millionths of a US dollar.
    pub cap_micros: i64,
    /// Kinds of action that always wait for a person in this job.
    pub must_ask: Vec<GrantAction>,
    pub check_in_hours: Option<u32>,
    pub plan_first: bool,
    pub status: OutcomeStatus,
    pub task_id: Option<TaskId>,
    pub next_check_in_at: Option<DateTime<Utc>>,
    pub deadline_noted_at: Option<DateTime<Utc>>,
    /// Why the spending limit refused a model call, until the limits change.
    pub limit_hit: Option<String>,
    pub created_at: DateTime<Utc>,
    pub started_at: Option<DateTime<Utc>>,
    pub ended_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CheckInKind {
    Routine,
    Deadline,
    Done,
}

/// The measured state of a job. No percentage: criteria met out of total.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct OutcomeFigures {
    pub met: u32,
    pub total: u32,
    /// Recorded cost; a lower bound when `unpriced_requests` is not zero.
    pub spent_micros: i64,
    /// Answered requests whose price is unknown.
    pub unpriced_requests: i64,
    pub open_tasks: i64,
    pub waiting_approvals: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CheckIn {
    pub at: DateTime<Utc>,
    pub kind: CheckInKind,
    #[serde(flatten)]
    pub figures: OutcomeFigures,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Spend {
    pub micros: i64,
    pub unpriced: i64,
}

#[derive(Debug, Clone)]
pub(crate) struct OutcomeStore {
    pool: SqlitePool,
}

const COLS: &str = "j.id, j.company_id, j.employee_id, j.result, j.details, j.criteria, j.deadline, \
    j.cap_micros, j.must_ask, j.check_in_hours, j.plan_first, j.status, j.task_id, j.next_check_in_at, \
    j.deadline_noted_at, j.limit_hit, j.created_at, j.started_at, j.ended_at";

/// The job's task and everything below it; `?1` is the job's task.
const TREE: &str = "WITH RECURSIVE tree(id) AS ( \
    SELECT ?1 UNION SELECT t.id FROM tasks t JOIN tree ON t.parent_id = tree.id) ";

fn db(e: impl std::fmt::Display) -> CoreError {
    CoreError::Internal(format!("outcome jobs: {e}"))
}

fn parse<T: std::str::FromStr>(s: &str, what: &str) -> CoreResult<T> {
    s.parse().map_err(|_| db(format!("bad {what} {s:?}")))
}

fn opt_ts(r: &SqliteRow, col: &str) -> CoreResult<Option<DateTime<Utc>>> {
    r.try_get::<Option<String>, _>(col)
        .map_err(db)?
        .map(|s| parse_ts(&s).map_err(db))
        .transpose()
}

fn job(r: &SqliteRow) -> CoreResult<OutcomeJob> {
    let text = |col: &str| r.try_get::<String, _>(col).map_err(db);
    let status = text("status")?;
    Ok(OutcomeJob {
        id: text("id")?,
        company_id: parse(&text("company_id")?, "company id")?,
        employee_id: parse(&text("employee_id")?, "employee id")?,
        result: text("result")?,
        details: text("details")?,
        criteria: serde_json::from_str(&text("criteria")?).map_err(db)?,
        deadline: parse_ts(&text("deadline")?).map_err(db)?,
        cap_micros: r.try_get("cap_micros").map_err(db)?,
        must_ask: serde_json::from_str(&text("must_ask")?).map_err(db)?,
        check_in_hours: r
            .try_get::<Option<i64>, _>("check_in_hours")
            .map_err(db)?
            .map(|h| u32::try_from(h).map_err(db))
            .transpose()?,
        plan_first: r.try_get::<i64, _>("plan_first").map_err(db)? != 0,
        status: OutcomeStatus::ALL
            .into_iter()
            .find(|s| s.as_str() == status)
            .ok_or_else(|| db(format!("bad status {status:?}")))?,
        task_id: r
            .try_get::<Option<String>, _>("task_id")
            .map_err(db)?
            .map(|s| parse(&s, "task id"))
            .transpose()?,
        next_check_in_at: opt_ts(r, "next_check_in_at")?,
        deadline_noted_at: opt_ts(r, "deadline_noted_at")?,
        limit_hit: r.try_get("limit_hit").map_err(db)?,
        created_at: parse_ts(&text("created_at")?).map_err(db)?,
        started_at: opt_ts(r, "started_at")?,
        ended_at: opt_ts(r, "ended_at")?,
    })
}

impl OutcomeStore {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    pub async fn insert(&self, j: &OutcomeJob, created_by: &str) -> CoreResult<()> {
        sqlx::query(
            "INSERT INTO outcome_jobs (id, company_id, employee_id, result, details, criteria, deadline,
                cap_micros, must_ask, check_in_hours, plan_first, status, created_by, created_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&j.id)
        .bind(j.company_id.to_string())
        .bind(j.employee_id.to_string())
        .bind(&j.result)
        .bind(&j.details)
        .bind(serde_json::to_string(&j.criteria).map_err(db)?)
        .bind(ts(j.deadline))
        .bind(j.cap_micros)
        .bind(serde_json::to_string(&j.must_ask).map_err(db)?)
        .bind(j.check_in_hours.map(i64::from))
        .bind(i64::from(j.plan_first))
        .bind(j.status.as_str())
        .bind(created_by)
        .bind(ts(j.created_at))
        .execute(&self.pool)
        .await
        .map_err(db)?;
        Ok(())
    }

    pub async fn get(&self, id: &str) -> CoreResult<OutcomeJob> {
        let row = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {COLS} FROM outcome_jobs j WHERE j.id = ?"
        )))
        .bind(id)
        .fetch_optional(&self.pool)
        .await
        .map_err(db)?
        .ok_or_else(|| CoreError::not_found("job", id.to_string()))?;
        job(&row)
    }

    /// A company's jobs, newest first.
    pub async fn of_company(&self, company: CompanyId) -> CoreResult<Vec<OutcomeJob>> {
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {COLS} FROM outcome_jobs j WHERE j.company_id = ? ORDER BY j.created_at DESC, j.id DESC"
        )))
        .bind(company.to_string())
        .fetch_all(&self.pool)
        .await
        .map_err(db)?
        .iter()
        .map(job)
        .collect()
    }

    /// Every job that has started and not ended.
    pub async fn open(&self) -> CoreResult<Vec<OutcomeJob>> {
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {COLS} FROM outcome_jobs j WHERE j.status IN ('active', 'paused') ORDER BY j.created_at"
        )))
        .fetch_all(&self.pool)
        .await
        .map_err(db)?
        .iter()
        .map(job)
        .collect()
    }

    /// The job `task` belongs to: its own, or that of a task above it.
    pub async fn of_task(&self, task: TaskId) -> CoreResult<Option<OutcomeJob>> {
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "WITH RECURSIVE up(id, parent_id, depth) AS (
                 SELECT id, parent_id, 0 FROM tasks WHERE id = ?1
                 UNION ALL SELECT t.id, t.parent_id, up.depth + 1
                 FROM tasks t JOIN up ON t.id = up.parent_id WHERE up.depth < {MAX_DEPTH})
             SELECT {COLS} FROM outcome_jobs j JOIN up ON j.task_id = up.id
             ORDER BY up.depth LIMIT 1"
        )))
        .bind(task.to_string())
        .fetch_optional(&self.pool)
        .await
        .map_err(db)?
        .as_ref()
        .map(job)
        .transpose()
    }

    /// The "this PC only" marks of the connected apps whose tools have ids
    /// `mcp.<app>.<tool>`: empty when no app is set up under `app`. The id is
    /// not the server's short name: a hyphen in it becomes `_` there.
    pub async fn app_this_pc_only(&self, app: &str) -> CoreResult<Vec<bool>> {
        let servers: Vec<(String, bool)> =
            sqlx::query_as("SELECT slug, this_pc_only FROM mcp_servers")
                .fetch_all(&self.pool)
                .await
                .map_err(db)?;
        Ok(servers
            .into_iter()
            .filter(|(slug, _)| tool_id_app(slug).as_deref() == Some(app))
            .map(|(_, this_pc_only)| this_pc_only)
            .collect())
    }

    /// The job a run works for, through the run's task.
    pub async fn of_run(&self, run: RunId) -> CoreResult<Option<OutcomeJob>> {
        let task: Option<Option<String>> =
            sqlx::query_scalar("SELECT task_id FROM agent_runs WHERE id = ?")
                .bind(run.to_string())
                .fetch_optional(&self.pool)
                .await
                .map_err(db)?;
        match task.flatten() {
            Some(t) => self.of_task(parse(&t, "task id")?).await,
            None => Ok(None),
        }
    }

    pub async fn started(&self, id: &str, task: TaskId, at: DateTime<Utc>) -> CoreResult<()> {
        let j = self.get(id).await?;
        let done = sqlx::query(
            "UPDATE outcome_jobs SET status = 'active', task_id = ?, started_at = ?, next_check_in_at = ?
             WHERE id = ? AND status = 'draft'",
        )
        .bind(task.to_string())
        .bind(ts(at))
        .bind(next_check_in(j.check_in_hours, at).map(ts))
        .bind(id)
        .execute(&self.pool)
        .await
        .map_err(db)?;
        if done.rows_affected() == 0 {
            return Err(CoreError::Conflict("this job was already started".into()));
        }
        Ok(())
    }

    /// Move to `to` when the job is in one of `from`; false when it is not.
    pub async fn set_status(
        &self,
        id: &str,
        from: &[OutcomeStatus],
        to: OutcomeStatus,
        at: DateTime<Utc>,
    ) -> CoreResult<bool> {
        let from: Vec<&str> = from.iter().map(|s| s.as_str()).collect();
        let ended = matches!(to, OutcomeStatus::Done | OutcomeStatus::Stopped);
        let done = sqlx::query(
            "UPDATE outcome_jobs SET status = ?1, ended_at = CASE WHEN ?2 THEN ?3 ELSE ended_at END
             WHERE id = ?4 AND status IN (SELECT value FROM json_each(?5))",
        )
        .bind(to.as_str())
        .bind(ended)
        .bind(ts(at))
        .bind(id)
        .bind(serde_json::to_string(&from).map_err(db)?)
        .execute(&self.pool)
        .await
        .map_err(db)?;
        Ok(done.rows_affected() > 0)
    }

    /// Store new limits. A moved deadline is announced again when it passes.
    pub async fn set_limits(&self, j: &OutcomeJob, now: DateTime<Utc>) -> CoreResult<()> {
        let next = match j.status {
            OutcomeStatus::Active | OutcomeStatus::Paused => next_check_in(j.check_in_hours, now),
            _ => None,
        };
        sqlx::query(
            "UPDATE outcome_jobs SET cap_micros = ?1, deadline = ?2, check_in_hours = ?3, must_ask = ?4,
                next_check_in_at = ?5, limit_hit = NULL,
                deadline_noted_at = CASE WHEN ?2 > ?6 THEN NULL ELSE deadline_noted_at END
             WHERE id = ?7",
        )
        .bind(j.cap_micros)
        .bind(ts(j.deadline))
        .bind(j.check_in_hours.map(i64::from))
        .bind(serde_json::to_string(&j.must_ask).map_err(db)?)
        .bind(next.map(ts))
        .bind(ts(now))
        .bind(&j.id)
        .execute(&self.pool)
        .await
        .map_err(db)?;
        Ok(())
    }

    /// Remember why the limit refused a call. True the first time.
    pub async fn note_limit(&self, id: &str, reason: &str) -> CoreResult<bool> {
        let done =
            sqlx::query("UPDATE outcome_jobs SET limit_hit = ? WHERE id = ? AND limit_hit IS NULL")
                .bind(reason)
                .bind(id)
                .execute(&self.pool)
                .await
                .map_err(db)?;
        Ok(done.rows_affected() > 0)
    }

    pub async fn schedule_next(&self, j: &OutcomeJob, now: DateTime<Utc>) -> CoreResult<()> {
        sqlx::query("UPDATE outcome_jobs SET next_check_in_at = ? WHERE id = ?")
            .bind(next_check_in(j.check_in_hours, now).map(ts))
            .bind(&j.id)
            .execute(&self.pool)
            .await
            .map_err(db)?;
        Ok(())
    }

    pub async fn note_deadline(&self, id: &str, at: DateTime<Utc>) -> CoreResult<()> {
        sqlx::query("UPDATE outcome_jobs SET deadline_noted_at = ? WHERE id = ?")
            .bind(ts(at))
            .bind(id)
            .execute(&self.pool)
            .await
            .map_err(db)?;
        Ok(())
    }

    /// What the job's task and its subtasks have cost so far.
    pub async fn spend(&self, root: TaskId) -> CoreResult<Spend> {
        let row = sqlx::query(sqlx::AssertSqlSafe(format!(
            "{TREE} SELECT COALESCE(SUM(u.cost_usd), 0.0) AS cost,
                COALESCE(SUM(u.success = 1 AND u.cost_usd IS NULL), 0) AS unpriced
             FROM model_usage u WHERE u.task_id IN (SELECT id FROM tree)"
        )))
        .bind(root.to_string())
        .fetch_one(&self.pool)
        .await
        .map_err(db)?;
        Ok(Spend {
            micros: aai_budget::usd_to_micros(row.try_get("cost").map_err(db)?).map_err(db)?,
            unpriced: row.try_get("unpriced").map_err(db)?,
        })
    }

    /// Open tasks of the job and the approvals they wait for.
    pub async fn open_work(&self, root: TaskId) -> CoreResult<(i64, i64)> {
        let row = sqlx::query(sqlx::AssertSqlSafe(format!(
            "{TREE} SELECT
                (SELECT COUNT(*) FROM tasks t WHERE t.id IN (SELECT id FROM tree)
                    AND t.status NOT IN ('completed', 'cancelled')) AS open,
                (SELECT COUNT(*) FROM tool_approvals a WHERE a.status = 'pending'
                    AND a.task_id IN (SELECT id FROM tree)) AS waiting"
        )))
        .bind(root.to_string())
        .fetch_one(&self.pool)
        .await
        .map_err(db)?;
        Ok((
            row.try_get("open").map_err(db)?,
            row.try_get("waiting").map_err(db)?,
        ))
    }

    /// The job's task and every task below it.
    pub async fn tree(&self, root: TaskId) -> CoreResult<Vec<TaskId>> {
        let ids: Vec<String> =
            sqlx::query_scalar(sqlx::AssertSqlSafe(format!("{TREE} SELECT id FROM tree")))
                .bind(root.to_string())
                .fetch_all(&self.pool)
                .await
                .map_err(db)?;
        ids.iter().map(|s| parse(s, "task id")).collect()
    }

    pub async fn add_check_in(&self, job: &str, c: &CheckIn) -> CoreResult<()> {
        let kind = match c.kind {
            CheckInKind::Routine => "routine",
            CheckInKind::Deadline => "deadline",
            CheckInKind::Done => "done",
        };
        let f = &c.figures;
        sqlx::query(
            "INSERT INTO outcome_check_ins (id, job_id, at, kind, met, total, spent_micros,
                unpriced_requests, open_tasks, waiting_approvals)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(uuid::Uuid::now_v7().to_string())
        .bind(job)
        .bind(ts(c.at))
        .bind(kind)
        .bind(i64::from(f.met))
        .bind(i64::from(f.total))
        .bind(f.spent_micros)
        .bind(f.unpriced_requests)
        .bind(f.open_tasks)
        .bind(f.waiting_approvals)
        .execute(&self.pool)
        .await
        .map_err(db)?;
        Ok(())
    }

    /// The latest check-ins of a job, newest first.
    pub async fn check_ins(&self, job: &str, limit: i64) -> CoreResult<Vec<CheckIn>> {
        sqlx::query(
            "SELECT at, kind, met, total, spent_micros, unpriced_requests, open_tasks, waiting_approvals
             FROM outcome_check_ins WHERE job_id = ? ORDER BY at DESC, id DESC LIMIT ?",
        )
        .bind(job)
        .bind(limit)
        .fetch_all(&self.pool)
        .await
        .map_err(db)?
        .iter()
        .map(|r| {
            let n = |col: &str| r.try_get::<i64, _>(col).map_err(db);
            Ok(CheckIn {
                at: parse_ts(&r.try_get::<String, _>("at").map_err(db)?).map_err(db)?,
                kind: match r.try_get::<String, _>("kind").map_err(db)?.as_str() {
                    "routine" => CheckInKind::Routine,
                    "deadline" => CheckInKind::Deadline,
                    "done" => CheckInKind::Done,
                    other => return Err(db(format!("bad check-in kind {other:?}"))),
                },
                figures: OutcomeFigures {
                    met: u32::try_from(n("met")?).map_err(db)?,
                    total: u32::try_from(n("total")?).map_err(db)?,
                    spent_micros: n("spent_micros")?,
                    unpriced_requests: n("unpriced_requests")?,
                    open_tasks: n("open_tasks")?,
                    waiting_approvals: n("waiting_approvals")?,
                },
            })
        })
        .collect()
    }
}

/// One rhythm from now. Check-ins missed while the app was closed are not
/// caught up one by one.
fn next_check_in(hours: Option<u32>, now: DateTime<Utc>) -> Option<DateTime<Utc>> {
    hours.map(|h| now + chrono::Duration::hours(i64::from(h)))
}

/// The app part of the ids of a server's tools, made by the same rule the
/// tools are registered with.
fn tool_id_app(slug: &str) -> Option<String> {
    let id = aai_workforce::mcp_tool_id(&format!("mcp.{slug}.t"))?;
    Some(id.strip_prefix("mcp.")?.strip_suffix(".t")?.to_string())
}
