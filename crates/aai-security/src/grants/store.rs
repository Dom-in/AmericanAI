//! SQL over the grant tables (migrations `0034_standing_grants.sql`
//! and `0135_timed_grants.sql`).
//! Every statement is a constant; values are always bound.

use super::types::{ActionKind, ArgScope, DAY_GRANT_HOURS, Grant, GrantId, GrantKind};
use crate::audit::{parse_risk, risk_str};
use crate::error::SecurityResult;
use aai_core::RiskLevel;
use aai_core::id::{CompanyId, EmployeeId, RunId};
use aai_storage::{StorageError, parse_ts, ts};
use chrono::{DateTime, Utc};
use sqlx::sqlite::SqliteRow;
use sqlx::{Row, SqliteExecutor};

const GRANT_SELECT: &str = "SELECT id, kind, company_id, employee_id, run_id, tool, action_kind, max_risk, \
     arg_scope, arg_fingerprint, arg_pattern, working_folder, summary, created_by_user, created_at, \
     expires_at, create_audit_seq, revoked_at, revoked_by, revoke_reason, use_count, last_used_at, \
     ends_after_hours FROM security_grants";

const INSERT_GRANT: &str = "INSERT INTO security_grants (id, kind, company_id, employee_id, run_id, tool, \
     action_kind, max_risk, arg_scope, arg_fingerprint, arg_pattern, working_folder, summary, \
     created_by_user, created_by_session, created_at, expires_at, create_audit_seq, ends_after_hours) \
     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19)";

/// Active grants of one employee for one tool, action and folder. Standing
/// grants of a company that forbids them and run grants of ended runs never
/// come back.
const CANDIDATES: &str = "SELECT g.* FROM security_grants g \
     WHERE g.company_id = ?1 AND g.employee_id = ?2 AND g.tool = ?3 AND g.action_kind = ?4 \
       AND g.working_folder = ?5 AND g.revoked_at IS NULL AND g.expires_at > ?6 \
       AND ((g.kind = 'standing' AND NOT EXISTS (SELECT 1 FROM security_grant_settings s \
                 WHERE s.company_id = g.company_id AND s.forbid_standing = 1)) \
         OR (g.kind = 'run' AND g.run_id = ?7 AND NOT EXISTS (SELECT 1 FROM security_grant_ended_runs r \
                 WHERE r.run_id = g.run_id))) \
     ORDER BY g.kind DESC, g.expires_at";

const NOTE_USE: &str = "UPDATE security_grants SET use_count = use_count + 1, last_used_at = ?2 \
     WHERE id = ?1 AND revoked_at IS NULL AND expires_at > ?2";

const REVOKE: &str = "UPDATE security_grants SET revoked_at = ?2, revoked_by = ?3, revoke_reason = ?4 \
     WHERE id = ?1 AND revoked_at IS NULL";

const FORBIDS: &str = "SELECT forbid_standing FROM security_grant_settings WHERE company_id = ?1";

const UPSERT_SETTING: &str = "INSERT INTO security_grant_settings (company_id, forbid_standing, updated_at, updated_by) \
     VALUES (?1, ?2, ?3, ?4) ON CONFLICT(company_id) DO UPDATE SET \
     forbid_standing = excluded.forbid_standing, updated_at = excluded.updated_at, updated_by = excluded.updated_by";

const ACTIVE_STANDING_IDS: &str = "SELECT id FROM security_grants \
     WHERE company_id = ?1 AND kind = 'standing' AND revoked_at IS NULL AND expires_at > ?2";

const OPEN_DAY_IDS: &str =
    "SELECT id FROM security_grants WHERE ends_after_hours IS NOT NULL AND revoked_at IS NULL";

const LATEST_TIME: &str = "SELECT latest_at FROM security_grant_clock WHERE id = 1";

const SAVE_TIME: &str = "INSERT INTO security_grant_clock (id, latest_at) VALUES (1, ?1) \
     ON CONFLICT(id) DO UPDATE SET latest_at = excluded.latest_at";

const RUN_ENDED: &str = "SELECT 1 FROM security_grant_ended_runs WHERE run_id = ?1";

const INSERT_ENDED_RUN: &str = "INSERT INTO security_grant_ended_runs (run_id, ended_at) VALUES (?1, ?2) ON CONFLICT(run_id) DO NOTHING";

const ACTIVE_RUN_IDS: &str =
    "SELECT id FROM security_grants WHERE run_id = ?1 AND revoked_at IS NULL";

const INSERT_APPROVAL: &str = "INSERT INTO security_grant_approvals (audit_seq, company_id, employee_id, tool, \
     action_kind, arg_fingerprint, working_folder, risk, decided_by, approved_at) \
     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)";

const COUNT_SAME_APPROVALS: &str = "SELECT COUNT(*) FROM security_grant_approvals \
     WHERE company_id = ?1 AND employee_id = ?2 AND tool = ?3 AND action_kind = ?4 \
       AND arg_fingerprint = ?5 AND working_folder = ?6 AND approved_at >= ?7";

fn corrupt(what: &str, v: &str) -> StorageError {
    StorageError::Corrupt(format!("security_grants {what} {v:?}"))
}

fn parse_id<T: std::str::FromStr>(what: &str, v: String) -> SecurityResult<T> {
    v.parse().map_err(|_| corrupt(what, &v).into())
}

fn opt_ts(v: Option<String>) -> SecurityResult<Option<DateTime<Utc>>> {
    Ok(v.as_deref().map(parse_ts).transpose()?)
}

fn grant_from_row(row: &SqliteRow) -> SecurityResult<Grant> {
    let kind: String = row.try_get("kind")?;
    let hours: Option<i64> = row.try_get("ends_after_hours")?;
    let kind = match (kind.as_str(), hours) {
        ("standing", None) => GrantKind::Standing,
        ("standing", Some(_)) => GrantKind::Day,
        ("run", None) => GrantKind::Run,
        (other, _) => return Err(corrupt("kind", other).into()),
    };
    let action: String = row.try_get("action_kind")?;
    let action = ActionKind::parse(&action).ok_or_else(|| corrupt("action_kind", &action))?;
    let risk: String = row.try_get("max_risk")?;
    let max_risk = parse_risk(&risk).ok_or_else(|| corrupt("max_risk", &risk))?;
    let scope: String = row.try_get("arg_scope")?;
    let pattern: Option<String> = row.try_get("arg_pattern")?;
    let arg_scope = match (scope.as_str(), pattern) {
        ("exact", None) => ArgScope::Exact,
        ("read_pattern", Some(p)) => ArgScope::ReadPattern {
            pattern: serde_json::from_str(&p)?,
        },
        (other, _) => return Err(corrupt("arg_scope", other).into()),
    };
    let run: Option<String> = row.try_get("run_id")?;
    Ok(Grant {
        id: parse_id("id", row.try_get("id")?)?,
        kind,
        company: parse_id("company_id", row.try_get("company_id")?)?,
        employee: parse_id("employee_id", row.try_get("employee_id")?)?,
        run: run.map(|r| parse_id("run_id", r)).transpose()?,
        tool: row.try_get("tool")?,
        action,
        max_risk,
        arg_scope,
        arg_fingerprint: row.try_get("arg_fingerprint")?,
        working_folder: row.try_get("working_folder")?,
        summary: row.try_get("summary")?,
        created_by: format!("user:{}", row.try_get::<String, _>("created_by_user")?),
        created_at: parse_ts(&row.try_get::<String, _>("created_at")?)?,
        expires_at: parse_ts(&row.try_get::<String, _>("expires_at")?)?,
        create_audit_seq: row.try_get("create_audit_seq")?,
        revoked_at: opt_ts(row.try_get("revoked_at")?)?,
        revoked_by: row.try_get("revoked_by")?,
        revoke_reason: row.try_get("revoke_reason")?,
        use_count: row.try_get("use_count")?,
        last_used_at: opt_ts(row.try_get("last_used_at")?)?,
    })
}

/// A grant to insert, with who created it.
pub(super) struct NewRow<'a> {
    pub grant: &'a Grant,
    pub session: String,
    pub pattern_json: Option<String>,
}

pub(super) async fn insert(ex: impl SqliteExecutor<'_>, r: NewRow<'_>) -> SecurityResult<()> {
    let g = r.grant;
    let user = g.created_by.trim_start_matches("user:").to_string();
    sqlx::query(INSERT_GRANT)
        .bind(g.id.to_string())
        .bind(match g.kind {
            GrantKind::Standing | GrantKind::Day => "standing",
            GrantKind::Run => "run",
        })
        .bind(g.company.to_string())
        .bind(g.employee.to_string())
        .bind(g.run.map(|r| r.to_string()))
        .bind(&g.tool)
        .bind(g.action.as_str())
        .bind(risk_str(g.max_risk))
        .bind(match g.arg_scope {
            ArgScope::Exact => "exact",
            ArgScope::ReadPattern { .. } => "read_pattern",
        })
        .bind(&g.arg_fingerprint)
        .bind(r.pattern_json)
        .bind(&g.working_folder)
        .bind(&g.summary)
        .bind(user)
        .bind(r.session)
        .bind(ts(g.created_at))
        .bind(ts(g.expires_at))
        .bind(g.create_audit_seq)
        .bind((g.kind == GrantKind::Day).then_some(DAY_GRANT_HOURS))
        .execute(ex)
        .await?;
    Ok(())
}

pub(super) async fn get(ex: impl SqliteExecutor<'_>, id: GrantId) -> SecurityResult<Option<Grant>> {
    let sql = sqlx::AssertSqlSafe(format!("{GRANT_SELECT} WHERE id = ?1"));
    let row = sqlx::query(sql)
        .bind(id.to_string())
        .fetch_optional(ex)
        .await?;
    row.as_ref().map(grant_from_row).transpose()
}

/// The grants that may cover a call; see [`CANDIDATES`].
#[allow(clippy::too_many_arguments)]
pub(super) async fn candidates(
    ex: impl SqliteExecutor<'_>,
    company: CompanyId,
    employee: EmployeeId,
    tool: &str,
    action: ActionKind,
    folder: &str,
    now: DateTime<Utc>,
    run: RunId,
) -> SecurityResult<Vec<Grant>> {
    let rows = sqlx::query(CANDIDATES)
        .bind(company.to_string())
        .bind(employee.to_string())
        .bind(tool)
        .bind(action.as_str())
        .bind(folder)
        .bind(ts(now))
        .bind(run.to_string())
        .fetch_all(ex)
        .await?;
    rows.iter().map(grant_from_row).collect()
}

/// Count one use; false when the grant stopped being active meanwhile.
pub(super) async fn note_use(
    ex: impl SqliteExecutor<'_>,
    id: GrantId,
    now: DateTime<Utc>,
) -> SecurityResult<bool> {
    let r = sqlx::query(NOTE_USE)
        .bind(id.to_string())
        .bind(ts(now))
        .execute(ex)
        .await?;
    Ok(r.rows_affected() == 1)
}

/// Revoke; false when it was already revoked.
pub(super) async fn revoke(
    ex: impl SqliteExecutor<'_>,
    id: GrantId,
    by: &str,
    reason: &str,
    now: DateTime<Utc>,
) -> SecurityResult<bool> {
    let r = sqlx::query(REVOKE)
        .bind(id.to_string())
        .bind(ts(now))
        .bind(by)
        .bind(reason)
        .execute(ex)
        .await?;
    Ok(r.rows_affected() == 1)
}

pub(super) async fn list(
    ex: impl SqliteExecutor<'_>,
    company: CompanyId,
    employee: Option<EmployeeId>,
) -> SecurityResult<Vec<Grant>> {
    let sql = sqlx::AssertSqlSafe(format!(
        "{GRANT_SELECT} WHERE company_id = ?1 AND (?2 IS NULL OR employee_id = ?2) \
         ORDER BY created_at DESC, id DESC"
    ));
    let rows = sqlx::query(sql)
        .bind(company.to_string())
        .bind(employee.map(|e| e.to_string()))
        .fetch_all(ex)
        .await?;
    rows.iter().map(grant_from_row).collect()
}

pub(super) async fn forbids_standing(
    ex: impl SqliteExecutor<'_>,
    company: CompanyId,
) -> SecurityResult<bool> {
    let row: Option<(i64,)> = sqlx::query_as(FORBIDS)
        .bind(company.to_string())
        .fetch_optional(ex)
        .await?;
    Ok(row.is_some_and(|(f,)| f == 1))
}

pub(super) async fn set_forbids(
    ex: impl SqliteExecutor<'_>,
    company: CompanyId,
    forbid: bool,
    by: &str,
    now: DateTime<Utc>,
) -> SecurityResult<()> {
    sqlx::query(UPSERT_SETTING)
        .bind(company.to_string())
        .bind(i64::from(forbid))
        .bind(ts(now))
        .bind(by)
        .execute(ex)
        .await?;
    Ok(())
}

pub(super) async fn active_standing_ids(
    ex: impl SqliteExecutor<'_>,
    company: CompanyId,
    now: DateTime<Utc>,
) -> SecurityResult<Vec<GrantId>> {
    let rows: Vec<(String,)> = sqlx::query_as(ACTIVE_STANDING_IDS)
        .bind(company.to_string())
        .bind(ts(now))
        .fetch_all(ex)
        .await?;
    rows.into_iter().map(|(id,)| parse_id("id", id)).collect()
}

/// Every day grant nobody ended yet, whatever the clock says about it.
pub(super) async fn open_day_ids(ex: impl SqliteExecutor<'_>) -> SecurityResult<Vec<GrantId>> {
    let rows: Vec<(String,)> = sqlx::query_as(OPEN_DAY_IDS).fetch_all(ex).await?;
    rows.into_iter().map(|(id,)| parse_id("id", id)).collect()
}

/// The latest time the grant policy saw, if it ever looked.
pub(super) async fn latest_time(
    ex: impl SqliteExecutor<'_>,
) -> SecurityResult<Option<DateTime<Utc>>> {
    let row: Option<(String,)> = sqlx::query_as(LATEST_TIME).fetch_optional(ex).await?;
    opt_ts(row.map(|(t,)| t))
}

pub(super) async fn save_time(
    ex: impl SqliteExecutor<'_>,
    at: DateTime<Utc>,
) -> SecurityResult<()> {
    sqlx::query(SAVE_TIME).bind(ts(at)).execute(ex).await?;
    Ok(())
}

pub(super) async fn run_ended(ex: impl SqliteExecutor<'_>, run: RunId) -> SecurityResult<bool> {
    let row: Option<(i64,)> = sqlx::query_as(RUN_ENDED)
        .bind(run.to_string())
        .fetch_optional(ex)
        .await?;
    Ok(row.is_some())
}

pub(super) async fn mark_run_ended(
    ex: impl SqliteExecutor<'_>,
    run: RunId,
    now: DateTime<Utc>,
) -> SecurityResult<()> {
    sqlx::query(INSERT_ENDED_RUN)
        .bind(run.to_string())
        .bind(ts(now))
        .execute(ex)
        .await?;
    Ok(())
}

pub(super) async fn active_run_ids(
    ex: impl SqliteExecutor<'_>,
    run: RunId,
) -> SecurityResult<Vec<GrantId>> {
    let rows: Vec<(String,)> = sqlx::query_as(ACTIVE_RUN_IDS)
        .bind(run.to_string())
        .fetch_all(ex)
        .await?;
    rows.into_iter().map(|(id,)| parse_id("id", id)).collect()
}

/// One recorded one-time approval.
pub(super) struct ApprovalRow<'a> {
    pub audit_seq: i64,
    pub company: CompanyId,
    pub employee: EmployeeId,
    pub tool: &'a str,
    pub action: ActionKind,
    pub fingerprint: &'a str,
    pub folder: &'a str,
    pub risk: RiskLevel,
    pub decided_by: String,
    pub at: DateTime<Utc>,
}

pub(super) async fn insert_approval(
    ex: impl SqliteExecutor<'_>,
    a: &ApprovalRow<'_>,
) -> SecurityResult<()> {
    sqlx::query(INSERT_APPROVAL)
        .bind(a.audit_seq)
        .bind(a.company.to_string())
        .bind(a.employee.to_string())
        .bind(a.tool)
        .bind(a.action.as_str())
        .bind(a.fingerprint)
        .bind(a.folder)
        .bind(risk_str(a.risk))
        .bind(&a.decided_by)
        .bind(ts(a.at))
        .execute(ex)
        .await?;
    Ok(())
}

pub(super) async fn count_same_approvals(
    ex: impl SqliteExecutor<'_>,
    a: &ApprovalRow<'_>,
    since: DateTime<Utc>,
) -> SecurityResult<i64> {
    let (n,): (i64,) = sqlx::query_as(COUNT_SAME_APPROVALS)
        .bind(a.company.to_string())
        .bind(a.employee.to_string())
        .bind(a.tool)
        .bind(a.action.as_str())
        .bind(a.fingerprint)
        .bind(a.folder)
        .bind(ts(since))
        .fetch_one(ex)
        .await?;
    Ok(n)
}
