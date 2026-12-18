//! Persistence for [`PauseRecord`]. Rows <-> types only; rules live in the service.

use super::{ActingHuman, PauseRecord, PauseScope};
use crate::repo::parse_id;
use aai_core::id::EmployeeId;
use aai_storage::{StorageError, parse_ts, ts};
use sqlx::sqlite::SqliteRow;
use sqlx::{Row, SqliteConnection};

pub(crate) struct PauseRepo;

/// The column list every SELECT below repeats (checked by a test).
#[cfg(test)]
const COLUMNS: &str = "id, company_id, scope_kind, scope_id, reason, paused_by_user, paused_by_session, paused_at, resumed_by_user, resumed_by_session, resumed_at, resume_note";

const INSERT: &str = "INSERT INTO org_pauses (id, company_id, scope_kind, scope_id, reason, paused_by_user, paused_by_session, paused_at)
     VALUES (?,?,?,?,?,?,?,?)";

const SELECT_ACTIVE_FOR_SCOPE: &str = "SELECT id, company_id, scope_kind, scope_id, reason, paused_by_user, paused_by_session, paused_at, resumed_by_user, resumed_by_session, resumed_at, resume_note
     FROM org_pauses WHERE scope_kind = ? AND scope_id = ? AND resumed_at IS NULL";

const CLOSE: &str = "UPDATE org_pauses SET resumed_by_user = ?, resumed_by_session = ?, resumed_at = ?, resume_note = ?
     WHERE id = ? AND resumed_at IS NULL";

const SELECT_BY_ID: &str = "SELECT id, company_id, scope_kind, scope_id, reason, paused_by_user, paused_by_session, paused_at, resumed_by_user, resumed_by_session, resumed_at, resume_note
     FROM org_pauses WHERE id = ?";

const SELECT_ACTIVE_FOR_COMPANY: &str = "SELECT id, company_id, scope_kind, scope_id, reason, paused_by_user, paused_by_session, paused_at, resumed_by_user, resumed_by_session, resumed_at, resume_note
     FROM org_pauses WHERE company_id = ? AND resumed_at IS NULL ORDER BY paused_at, id";

const SELECT_HISTORY_FOR_COMPANY: &str = "SELECT id, company_id, scope_kind, scope_id, reason, paused_by_user, paused_by_session, paused_at, resumed_by_user, resumed_by_session, resumed_at, resume_note
     FROM org_pauses WHERE company_id = ? ORDER BY paused_at DESC, id DESC LIMIT ?";

/// The worker's check: the broadest active pause covering one employee, in a
/// single statement. `?1` is the employee id. The department chain is walked
/// upwards through `parent_id` (`UNION` stops on a corrupt cycle). Every
/// branch of the `OR` is served by `idx_org_pauses_active`.
pub const SELECT_PAUSE_FOR_EMPLOYEE: &str = "WITH RECURSIVE
    target(company_id, department_id) AS (
        SELECT company_id, department_id FROM employees WHERE id = ?1
    ),
    chain(id, parent_id) AS (
        SELECT d.id, d.parent_id FROM departments d JOIN target t ON d.id = t.department_id
        UNION
        SELECT d.id, d.parent_id FROM departments d JOIN chain c ON d.id = c.parent_id
    )
SELECT p.id, p.company_id, p.scope_kind, p.scope_id, p.reason, p.paused_by_user, p.paused_by_session, p.paused_at, p.resumed_by_user, p.resumed_by_session, p.resumed_at, p.resume_note
FROM org_pauses p
WHERE p.resumed_at IS NULL
  AND (   (p.scope_kind = 'employee' AND p.scope_id = ?1)
       OR (p.scope_kind = 'department' AND p.scope_id IN (SELECT id FROM chain))
       OR (p.scope_kind = 'company' AND p.scope_id IN (SELECT company_id FROM target)))
ORDER BY CASE p.scope_kind WHEN 'company' THEN 0 WHEN 'department' THEN 1 ELSE 2 END, p.paused_at, p.id
LIMIT 1";

impl PauseRepo {
    pub(crate) async fn insert(
        conn: &mut SqliteConnection,
        p: &PauseRecord,
    ) -> Result<(), StorageError> {
        sqlx::query(INSERT)
            .bind(&p.id)
            .bind(p.company_id.to_string())
            .bind(p.scope.kind_str())
            .bind(p.scope.id_string())
            .bind(&p.reason)
            .bind(&p.paused_by.user_id)
            .bind(&p.paused_by.session_id)
            .bind(ts(p.paused_at))
            .execute(conn)
            .await?;
        Ok(())
    }

    pub(crate) async fn active_for_scope(
        conn: &mut SqliteConnection,
        scope: PauseScope,
    ) -> Result<Option<PauseRecord>, StorageError> {
        let row = sqlx::query(SELECT_ACTIVE_FOR_SCOPE)
            .bind(scope.kind_str())
            .bind(scope.id_string())
            .fetch_optional(conn)
            .await?;
        row.as_ref().map(from_row).transpose()
    }

    /// Close an active pause. Returns whether a row was still active.
    pub(crate) async fn close(
        conn: &mut SqliteConnection,
        id: &str,
        by: &ActingHuman,
        at: chrono::DateTime<chrono::Utc>,
        note: &str,
    ) -> Result<bool, StorageError> {
        let r = sqlx::query(CLOSE)
            .bind(&by.user_id)
            .bind(&by.session_id)
            .bind(ts(at))
            .bind(note)
            .bind(id)
            .execute(conn)
            .await?;
        Ok(r.rows_affected() > 0)
    }

    pub(crate) async fn get(
        conn: &mut SqliteConnection,
        id: &str,
    ) -> Result<Option<PauseRecord>, StorageError> {
        let row = sqlx::query(SELECT_BY_ID)
            .bind(id)
            .fetch_optional(conn)
            .await?;
        row.as_ref().map(from_row).transpose()
    }

    pub(crate) async fn for_employee(
        conn: &mut SqliteConnection,
        employee: EmployeeId,
    ) -> Result<Option<PauseRecord>, StorageError> {
        let row = sqlx::query(SELECT_PAUSE_FOR_EMPLOYEE)
            .bind(employee.to_string())
            .fetch_optional(conn)
            .await?;
        row.as_ref().map(from_row).transpose()
    }

    pub(crate) async fn active_for_company(
        conn: &mut SqliteConnection,
        company: aai_core::id::CompanyId,
    ) -> Result<Vec<PauseRecord>, StorageError> {
        let rows = sqlx::query(SELECT_ACTIVE_FOR_COMPANY)
            .bind(company.to_string())
            .fetch_all(conn)
            .await?;
        rows.iter().map(from_row).collect()
    }

    pub(crate) async fn history_for_company(
        conn: &mut SqliteConnection,
        company: aai_core::id::CompanyId,
        limit: u32,
    ) -> Result<Vec<PauseRecord>, StorageError> {
        let rows = sqlx::query(SELECT_HISTORY_FOR_COMPANY)
            .bind(company.to_string())
            .bind(i64::from(limit))
            .fetch_all(conn)
            .await?;
        rows.iter().map(from_row).collect()
    }
}

fn scope_from(kind: &str, id: &str) -> Result<PauseScope, StorageError> {
    Ok(match kind {
        "company" => PauseScope::Company(parse_id("company", id)?),
        "department" => PauseScope::Department(parse_id("department", id)?),
        "employee" => PauseScope::Employee(parse_id("employee", id)?),
        other => {
            return Err(StorageError::Corrupt(format!(
                "unknown pause scope kind {other:?}"
            )));
        }
    })
}

fn from_row(r: &SqliteRow) -> Result<PauseRecord, StorageError> {
    let company_id: String = r.try_get("company_id")?;
    let kind: String = r.try_get("scope_kind")?;
    let scope_id: String = r.try_get("scope_id")?;
    let resumed_by_user: Option<String> = r.try_get("resumed_by_user")?;
    let resumed_by_session: Option<String> = r.try_get("resumed_by_session")?;
    let resumed_by = match (resumed_by_user, resumed_by_session) {
        (Some(user_id), Some(session_id)) => Some(ActingHuman {
            user_id,
            session_id,
        }),
        (None, None) => None,
        _ => {
            return Err(StorageError::Corrupt(
                "pause row has a half-recorded resume".into(),
            ));
        }
    };
    let resumed_at: Option<String> = r.try_get("resumed_at")?;
    Ok(PauseRecord {
        id: r.try_get("id")?,
        company_id: parse_id("company", &company_id)?,
        scope: scope_from(&kind, &scope_id)?,
        reason: r.try_get("reason")?,
        paused_by: ActingHuman {
            user_id: r.try_get("paused_by_user")?,
            session_id: r.try_get("paused_by_session")?,
        },
        paused_at: parse_ts(r.try_get("paused_at")?)?,
        resumed_by,
        resumed_at: resumed_at.map(|s| parse_ts(&s)).transpose()?,
        resume_note: r.try_get("resume_note")?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn select_lists_match_the_column_constant() {
        for sql in [
            SELECT_ACTIVE_FOR_SCOPE,
            SELECT_BY_ID,
            SELECT_ACTIVE_FOR_COMPANY,
            SELECT_HISTORY_FOR_COMPANY,
        ] {
            assert!(sql.starts_with(&format!("SELECT {COLUMNS}\n")), "{sql}");
        }
    }

    #[test]
    fn unknown_scope_kind_is_corrupt_not_ignored() {
        assert!(matches!(
            scope_from("team", "x"),
            Err(StorageError::Corrupt(_))
        ));
        assert!(matches!(
            scope_from("employee", "not-an-id"),
            Err(StorageError::Corrupt(_))
        ));
    }
}
