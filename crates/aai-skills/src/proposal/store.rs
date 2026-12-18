//! SQL for `skill_proposals` (migration `0036_skill_proposals.sql`).
//!
//! Read-then-write operations take a `BEGIN IMMEDIATE` transaction and use
//! only its connection; nothing here holds a transaction across another pool
//! query, so the single-connection in-memory test database cannot deadlock.

use super::{ProposalOrigin, ProposalState, SkillProposal};
use aai_storage::{StorageError, parse_ts, ts};
use chrono::{DateTime, Utc};
use sqlx::sqlite::SqliteRow;
use sqlx::{Row, Sqlite, SqliteConnection, SqlitePool, Transaction};

type Result<T> = std::result::Result<T, StorageError>;

const SQL_INSERT: &str = "INSERT INTO skill_proposals
    (id, origin, state, revision, company_id, employee_id, task_id, source_ref, skill_name, skill_md,
     ceiling, findings, proposed_by, created_at, updated_at)
    VALUES (?, ?, 'pending', 1, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)";
const SQL_BY_ID: &str = "SELECT * FROM skill_proposals WHERE id = ?";
const SQL_BY_SOURCE: &str = "SELECT * FROM skill_proposals WHERE task_id = ? AND source_ref = ?";
const SQL_LIST: &str = "SELECT * FROM skill_proposals ORDER BY created_at DESC, id DESC";
const SQL_LIST_STATE: &str =
    "SELECT * FROM skill_proposals WHERE state = ? ORDER BY created_at DESC, id DESC";
const SQL_SET_TEXT: &str = "UPDATE skill_proposals
    SET skill_md = ?, skill_name = ?, findings = ?, revision = revision + 1, edited_by = ?, updated_at = ?
    WHERE id = ? AND state = 'pending'";
const SQL_CLAIM: &str = "UPDATE skill_proposals SET state = 'approving', updated_at = ?
    WHERE id = ? AND state = 'pending'";
const SQL_FINISH: &str = "UPDATE skill_proposals
    SET state = 'approved', package_id = ?, version = ?, decided_by = ?, decided_at = ?, last_error = NULL, updated_at = ?
    WHERE id = ? AND state = 'approving'";
const SQL_RELEASE: &str =
    "UPDATE skill_proposals SET state = 'pending', last_error = ?, updated_at = ?
    WHERE id = ? AND state = 'approving'";
const SQL_RELEASE_ALL: &str =
    "UPDATE skill_proposals SET state = 'pending', last_error = ?, updated_at = ?
    WHERE state = 'approving'";
const SQL_NOTE_ERROR: &str =
    "UPDATE skill_proposals SET last_error = ?, updated_at = ? WHERE id = ?";
const SQL_REJECT: &str = "UPDATE skill_proposals
    SET state = 'rejected', decided_by = ?, decided_at = ?, decision_note = ?, updated_at = ?
    WHERE id = ? AND state = 'pending'";
/// 1 when the named skill of the named package is locked.
const SQL_LOCKED: &str = "SELECT COUNT(*) AS n FROM skill_lifecycle WHERE package_id = ? AND skill_name = ? AND locked = 1";

fn corrupt(what: &str, value: &str) -> StorageError {
    StorageError::Corrupt(format!("{what} {value:?}"))
}

fn opt_ts(s: Option<String>) -> Result<Option<DateTime<Utc>>> {
    s.as_deref().map(parse_ts).transpose()
}

fn from_row(r: &SqliteRow) -> Result<SkillProposal> {
    let origin: String = r.get("origin");
    let state: String = r.get("state");
    Ok(SkillProposal {
        id: r.get("id"),
        origin: ProposalOrigin::parse(&origin)
            .ok_or_else(|| corrupt("proposal origin", &origin))?,
        state: ProposalState::parse(&state).ok_or_else(|| corrupt("proposal state", &state))?,
        revision: r.get("revision"),
        company_id: r.get("company_id"),
        employee_id: r.get("employee_id"),
        task_id: r.get("task_id"),
        source_ref: r.get("source_ref"),
        skill_name: r.get("skill_name"),
        skill_md: r.get("skill_md"),
        ceiling: serde_json::from_str(r.get("ceiling"))?,
        findings: serde_json::from_str(r.get("findings"))?,
        proposed_by: r.get("proposed_by"),
        edited_by: r.get("edited_by"),
        decided_by: r.get("decided_by"),
        decided_at: opt_ts(r.get("decided_at"))?,
        decision_note: r.get("decision_note"),
        package_id: r.get("package_id"),
        version: r.get("version"),
        last_error: r.get("last_error"),
        created_at: parse_ts(r.get("created_at"))?,
        updated_at: parse_ts(r.get("updated_at"))?,
    })
}

pub(crate) async fn begin(pool: &SqlitePool) -> Result<Transaction<'static, Sqlite>> {
    Ok(pool.begin_with("BEGIN IMMEDIATE").await?)
}

pub(crate) async fn get(conn: &mut SqliteConnection, id: &str) -> Result<Option<SkillProposal>> {
    let row = sqlx::query(SQL_BY_ID)
        .bind(id)
        .fetch_optional(&mut *conn)
        .await?;
    row.as_ref().map(from_row).transpose()
}

pub(crate) async fn by_source(
    conn: &mut SqliteConnection,
    task_id: &str,
    source_ref: &str,
) -> Result<Option<SkillProposal>> {
    let row = sqlx::query(SQL_BY_SOURCE)
        .bind(task_id)
        .bind(source_ref)
        .fetch_optional(&mut *conn)
        .await?;
    row.as_ref().map(from_row).transpose()
}

pub(crate) async fn insert(conn: &mut SqliteConnection, p: &SkillProposal) -> Result<()> {
    sqlx::query(SQL_INSERT)
        .bind(&p.id)
        .bind(p.origin.as_str())
        .bind(&p.company_id)
        .bind(&p.employee_id)
        .bind(&p.task_id)
        .bind(&p.source_ref)
        .bind(&p.skill_name)
        .bind(&p.skill_md)
        .bind(serde_json::to_string(&p.ceiling)?)
        .bind(serde_json::to_string(&p.findings)?)
        .bind(&p.proposed_by)
        .bind(ts(p.created_at))
        .bind(ts(p.updated_at))
        .execute(&mut *conn)
        .await?;
    Ok(())
}

pub(crate) async fn list(
    pool: &SqlitePool,
    state: Option<ProposalState>,
) -> Result<Vec<SkillProposal>> {
    let rows = match state {
        Some(s) => {
            sqlx::query(SQL_LIST_STATE)
                .bind(s.as_str())
                .fetch_all(pool)
                .await?
        }
        None => sqlx::query(SQL_LIST).fetch_all(pool).await?,
    };
    rows.iter().map(from_row).collect()
}

pub(crate) async fn by_id(pool: &SqlitePool, id: &str) -> Result<Option<SkillProposal>> {
    let mut conn = pool.acquire().await?;
    get(&mut conn, id).await
}

/// Replace the text of a pending proposal. Returns whether a row changed.
pub(crate) async fn set_text(
    conn: &mut SqliteConnection,
    id: &str,
    text: &str,
    name: &str,
    findings: &[crate::scan::Finding],
    by: &str,
) -> Result<bool> {
    let r = sqlx::query(SQL_SET_TEXT)
        .bind(text)
        .bind(name)
        .bind(serde_json::to_string(findings)?)
        .bind(by)
        .bind(ts(aai_core::now()))
        .bind(id)
        .execute(&mut *conn)
        .await?;
    Ok(r.rows_affected() > 0)
}

pub(crate) async fn claim(conn: &mut SqliteConnection, id: &str) -> Result<bool> {
    let r = sqlx::query(SQL_CLAIM)
        .bind(ts(aai_core::now()))
        .bind(id)
        .execute(&mut *conn)
        .await?;
    Ok(r.rows_affected() > 0)
}

pub(crate) async fn is_locked(
    conn: &mut SqliteConnection,
    package_id: &str,
    skill_name: &str,
) -> Result<bool> {
    let n: i64 = sqlx::query(SQL_LOCKED)
        .bind(package_id)
        .bind(skill_name)
        .fetch_one(&mut *conn)
        .await?
        .get("n");
    Ok(n > 0)
}

pub(crate) async fn finish(
    pool: &SqlitePool,
    id: &str,
    package_id: &str,
    version: &str,
    by: &str,
) -> Result<bool> {
    let now = ts(aai_core::now());
    let r = sqlx::query(SQL_FINISH)
        .bind(package_id)
        .bind(version)
        .bind(by)
        .bind(&now)
        .bind(&now)
        .bind(id)
        .execute(pool)
        .await?;
    Ok(r.rows_affected() > 0)
}

pub(crate) async fn release(pool: &SqlitePool, id: &str, error: &str) -> Result<bool> {
    let r = sqlx::query(SQL_RELEASE)
        .bind(error)
        .bind(ts(aai_core::now()))
        .bind(id)
        .execute(pool)
        .await?;
    Ok(r.rows_affected() > 0)
}

pub(crate) async fn release_all(pool: &SqlitePool, error: &str) -> Result<u64> {
    let r = sqlx::query(SQL_RELEASE_ALL)
        .bind(error)
        .bind(ts(aai_core::now()))
        .execute(pool)
        .await?;
    Ok(r.rows_affected())
}

pub(crate) async fn note_error(pool: &SqlitePool, id: &str, error: &str) -> Result<()> {
    sqlx::query(SQL_NOTE_ERROR)
        .bind(error)
        .bind(ts(aai_core::now()))
        .bind(id)
        .execute(pool)
        .await?;
    Ok(())
}

pub(crate) async fn reject(
    conn: &mut SqliteConnection,
    id: &str,
    by: &str,
    note: &str,
) -> Result<bool> {
    let now = ts(aai_core::now());
    let r = sqlx::query(SQL_REJECT)
        .bind(by)
        .bind(&now)
        .bind(note)
        .bind(&now)
        .bind(id)
        .execute(&mut *conn)
        .await?;
    Ok(r.rows_affected() > 0)
}
