//! Persistence of install requests. SQL is constant text; read-then-write
//! steps run in `BEGIN IMMEDIATE` transactions.

use super::{Assignee, InstallRecord, InstallState, RequestedBy};
use crate::error::{KitResult, ProjectKitError};
use aai_core::id::{CompanyId, EmployeeId, TaskId};
use aai_storage::{StorageError, parse_ts, ts};
use chrono::{DateTime, Utc};
use sqlx::sqlite::SqliteRow;
use sqlx::{Row, SqlitePool};
use std::str::FromStr;

const COLS: &str = "id, prereq_id, recipe_id, package, company_id, assignee_kind, assigned_employee_id, assignee_name, task_id, command, command_sha256, accept_licence, requested_by_user, requested_by_session, requested_at, preapproval_expires_at, preapproval_used_at, state, exit_code, version, error, details, updated_at, finished_at";

fn id<T: FromStr>(what: &str, s: &str) -> KitResult<T> {
    T::from_str(s).map_err(|_| StorageError::Corrupt(format!("{what} id {s:?}")).into())
}

fn opt_ts(v: Option<String>) -> KitResult<Option<DateTime<Utc>>> {
    Ok(v.as_deref().map(parse_ts).transpose()?)
}

fn from_row(r: &SqliteRow) -> KitResult<InstallRecord> {
    let assigned: EmployeeId = id("employee", &r.try_get::<String, _>("assigned_employee_id")?)?;
    let assignee = match r.try_get::<String, _>("assignee_kind")?.as_str() {
        "boss" => Assignee::Boss,
        "employee" => Assignee::Employee {
            employee_id: assigned,
        },
        other => return Err(StorageError::Corrupt(format!("assignee kind {other:?}")).into()),
    };
    Ok(InstallRecord {
        id: id("install request", &r.try_get::<String, _>("id")?)?,
        prereq_id: r.try_get("prereq_id")?,
        recipe_id: r.try_get("recipe_id")?,
        package: r.try_get("package")?,
        company_id: id::<CompanyId>("company", &r.try_get::<String, _>("company_id")?)?,
        assignee,
        assigned_employee_id: assigned,
        assignee_name: r.try_get("assignee_name")?,
        task_id: r
            .try_get::<Option<String>, _>("task_id")?
            .map(|t| id::<TaskId>("task", &t))
            .transpose()?,
        command: r.try_get("command")?,
        command_sha256: r.try_get("command_sha256")?,
        accept_licence: r.try_get::<i64, _>("accept_licence")? == 1,
        requested_by: RequestedBy {
            user: r.try_get("requested_by_user")?,
            session: r.try_get("requested_by_session")?,
        },
        requested_at: parse_ts(&r.try_get::<String, _>("requested_at")?)?,
        preapproval_expires_at: parse_ts(&r.try_get::<String, _>("preapproval_expires_at")?)?,
        preapproval_used_at: opt_ts(r.try_get("preapproval_used_at")?)?,
        state: InstallState::parse(&r.try_get::<String, _>("state")?)?,
        exit_code: r
            .try_get::<Option<i64>, _>("exit_code")?
            .map(|c| i32::try_from(c).unwrap_or(i32::MIN)),
        version: r.try_get("version")?,
        error: r.try_get("error")?,
        details: r.try_get("details")?,
        updated_at: parse_ts(&r.try_get::<String, _>("updated_at")?)?,
        finished_at: opt_ts(r.try_get("finished_at")?)?,
    })
}

#[derive(Clone)]
pub(crate) struct InstallStore {
    pool: SqlitePool,
}

impl InstallStore {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    pub async fn insert(&self, r: &InstallRecord) -> KitResult<()> {
        let kind = match r.assignee {
            Assignee::Boss => "boss",
            Assignee::Employee { .. } => "employee",
        };
        let res = sqlx::query(sqlx::AssertSqlSafe(format!(
            "INSERT INTO project_install_requests ({COLS}) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)"
        )))
        .bind(r.id.to_string())
        .bind(&r.prereq_id)
        .bind(&r.recipe_id)
        .bind(&r.package)
        .bind(r.company_id.to_string())
        .bind(kind)
        .bind(r.assigned_employee_id.to_string())
        .bind(&r.assignee_name)
        .bind(r.task_id.map(|t| t.to_string()))
        .bind(&r.command)
        .bind(&r.command_sha256)
        .bind(i64::from(r.accept_licence))
        .bind(&r.requested_by.user)
        .bind(&r.requested_by.session)
        .bind(ts(r.requested_at))
        .bind(ts(r.preapproval_expires_at))
        .bind(r.preapproval_used_at.map(ts))
        .bind(r.state.as_str())
        .bind(r.exit_code.map(i64::from))
        .bind(&r.version)
        .bind(&r.error)
        .bind(&r.details)
        .bind(ts(r.updated_at))
        .bind(r.finished_at.map(ts))
        .execute(&self.pool)
        .await;
        match res {
            Ok(_) => Ok(()),
            Err(sqlx::Error::Database(d)) if d.is_unique_violation() => {
                Err(ProjectKitError::Conflict(format!(
                    "an install of {} is already requested and not finished",
                    r.prereq_id
                )))
            }
            Err(e) => Err(e.into()),
        }
    }

    pub async fn get(&self, request: uuid::Uuid) -> KitResult<InstallRecord> {
        let row = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {COLS} FROM project_install_requests WHERE id=?"
        )))
        .bind(request.to_string())
        .fetch_optional(&self.pool)
        .await?
        .ok_or_else(|| ProjectKitError::NotFound(format!("install request {request}")))?;
        from_row(&row)
    }

    pub async fn set_task(
        &self,
        request: uuid::Uuid,
        task: TaskId,
        now: DateTime<Utc>,
    ) -> KitResult<()> {
        sqlx::query("UPDATE project_install_requests SET task_id=?, updated_at=? WHERE id=?")
            .bind(task.to_string())
            .bind(ts(now))
            .bind(request.to_string())
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Use the pre-approval of the open request of `employee` bound to
    /// `sha256`. `Ok(None)` when there is no such request (normal approval applies).
    pub async fn consume(
        &self,
        employee: EmployeeId,
        sha256: &str,
        now: DateTime<Utc>,
    ) -> KitResult<Option<Result<InstallRecord, String>>> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let row = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {COLS} FROM project_install_requests WHERE assigned_employee_id=? AND command_sha256=? AND preapproval_used_at IS NULL AND state='waiting'"
        )))
        .bind(employee.to_string())
        .bind(sha256)
        .fetch_optional(&mut *tx)
        .await?;
        let Some(row) = row else {
            tx.commit().await?;
            return Ok(None);
        };
        let mut rec = from_row(&row)?;
        if now > rec.preapproval_expires_at {
            tx.commit().await?;
            return Ok(Some(Err(format!(
                "the owner's approval for install request {} expired at {}; it needs a new approval",
                rec.id,
                ts(rec.preapproval_expires_at)
            ))));
        }
        sqlx::query("UPDATE project_install_requests SET preapproval_used_at=?, state='installing', updated_at=? WHERE id=?")
            .bind(ts(now))
            .bind(ts(now))
            .bind(rec.id.to_string())
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        rec.preapproval_used_at = Some(now);
        rec.state = InstallState::Installing;
        rec.updated_at = now;
        Ok(Some(Ok(rec)))
    }

    /// Record the final state once; a request already finished is left as it was.
    #[allow(clippy::too_many_arguments)]
    pub async fn finish(
        &self,
        request: uuid::Uuid,
        state: InstallState,
        exit_code: Option<i32>,
        version: Option<&str>,
        error: Option<&str>,
        details: Option<&str>,
        now: DateTime<Utc>,
    ) -> KitResult<InstallRecord> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let row = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {COLS} FROM project_install_requests WHERE id=?"
        )))
        .bind(request.to_string())
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| ProjectKitError::NotFound(format!("install request {request}")))?;
        let current = from_row(&row)?;
        if current.state.is_final() {
            tx.commit().await?;
            return Err(ProjectKitError::Conflict(format!(
                "install request {request} already finished as {}",
                current.state.as_str()
            )));
        }
        sqlx::query("UPDATE project_install_requests SET state=?, exit_code=?, version=?, error=?, details=?, updated_at=?, finished_at=? WHERE id=?")
            .bind(state.as_str())
            .bind(exit_code.map(i64::from))
            .bind(version)
            .bind(error)
            .bind(details)
            .bind(ts(now))
            .bind(ts(now))
            .bind(request.to_string())
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        self.get(request).await
    }
}
