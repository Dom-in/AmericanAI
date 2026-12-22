//! Storage of versioned chains, and the employee facts staffing reads from
//! the organisation's `employees` table.

use crate::chain::{Chain, StoredChain};
use crate::eligibility::{StaffingSubject, UnratedOverride};
use crate::position::Position;
use crate::sql::*;
use crate::store::{
    ActingHuman, StaffingStore, corrupt, employee_col, stored_time, write_override,
};
use crate::{StaffingError, StaffingResult};
use aai_core::id::EmployeeId;
use aai_storage::{parse_ts, ts};
use chrono::{DateTime, Utc};
use sqlx::sqlite::SqliteRow;
use sqlx::{Row, SqliteConnection};

fn chain_from_row(employee: EmployeeId, r: &SqliteRow) -> StaffingResult<StoredChain> {
    let chain: Chain = serde_json::from_str(r.try_get("chain")?)?;
    if chain.employee_id != employee {
        return Err(corrupt("chain owner", &chain.employee_id.to_string()));
    }
    Ok(StoredChain {
        chain,
        version: r.try_get("version")?,
        saved_by: r.try_get("saved_by_user")?,
        session_id: r.try_get("saved_by_session")?,
        note: r.try_get("note")?,
        reverted_from: r.try_get("reverted_from")?,
        saved_at: parse_ts(r.try_get("saved_at")?)?,
    })
}

/// `uses_tools` / `needs_vision` from the employee's profile JSON, with the
/// organisation's defaults: a profile without a model policy requires tools.
fn profile_needs(profile: &str) -> StaffingResult<(bool, bool)> {
    let v: serde_json::Value = serde_json::from_str(profile)?;
    let has_tools = v
        .get("tool_permissions")
        .and_then(|t| t.as_array())
        .is_some_and(|a| !a.is_empty());
    let policy = v.get("model_policy");
    let flag = |name: &str, default: bool| {
        policy
            .and_then(|p| p.get(name))
            .and_then(|f| f.as_bool())
            .unwrap_or(default)
    };
    Ok((
        has_tools || flag("requires_tools", true),
        flag("requires_vision", false),
    ))
}

/// Insert the next version of `chain` inside the caller's transaction.
/// `expected`: `Some(v)` refuses unless the current version is `v` (`None`
/// inside = no chain yet); `None` skips the check.
pub(crate) async fn insert_chain_version(
    conn: &mut SqliteConnection,
    chain: &Chain,
    expected: Option<Option<i64>>,
    by: &ActingHuman,
    note: &str,
    reverted_from: Option<i64>,
    now: DateTime<Utc>,
) -> StaffingResult<StoredChain> {
    let now = stored_time(now);
    let employee = chain.employee_id.to_string();
    let current: Option<i64> = sqlx::query(SELECT_MAX_VERSION)
        .bind(&employee)
        .fetch_one(&mut *conn)
        .await?
        .try_get("v")?;
    if let Some(expected_version) = expected
        && current != expected_version
    {
        return Err(StaffingError::Conflict(format!(
            "the chain changed since you opened it (now version {}, you edited {})",
            current.map_or("none".into(), |v| v.to_string()),
            expected_version.map_or("none".into(), |v| v.to_string())
        )));
    }
    let version = current.unwrap_or(0) + 1;
    sqlx::query(INSERT_CHAIN)
        .bind(&employee)
        .bind(version)
        .bind(serde_json::to_string(chain)?)
        .bind(&by.user_id)
        .bind(&by.session_id)
        .bind(note)
        .bind(reverted_from)
        .bind(ts(now))
        .execute(&mut *conn)
        .await?;
    Ok(StoredChain {
        chain: chain.clone(),
        version,
        saved_by: by.user_id.clone(),
        session_id: by.session_id.clone(),
        note: note.to_string(),
        reverted_from,
        saved_at: now,
    })
}

impl StaffingStore {
    /// The employee as recorded by the organisation. Every service call
    /// loads its subjects here; callers never supply company or position.
    pub async fn load_subject(&self, employee: EmployeeId) -> StaffingResult<StaffingSubject> {
        let row = sqlx::query(SELECT_EMPLOYEE)
            .bind(employee.to_string())
            .fetch_optional(&self.pool)
            .await?
            .ok_or_else(|| StaffingError::NotFound(format!("employee {employee}")))?;
        let role: String = row.try_get("role_kind")?;
        let company: String = row.try_get("company_id")?;
        let (uses_tools, needs_vision) = profile_needs(row.try_get("profile")?)?;
        Ok(StaffingSubject {
            employee_id: employee_col(row.try_get("id")?)?,
            company_id: company
                .parse()
                .map_err(|_| corrupt("company id", &company))?,
            name: row.try_get("name")?,
            position: Position::parse(&role).ok_or_else(|| corrupt("role kind", &role))?,
            uses_tools,
            needs_vision,
        })
    }

    pub async fn current_chain(&self, employee: EmployeeId) -> StaffingResult<Option<StoredChain>> {
        let row = sqlx::query(SELECT_CURRENT_CHAIN)
            .bind(employee.to_string())
            .fetch_optional(&self.pool)
            .await?;
        row.map(|r| chain_from_row(employee, &r)).transpose()
    }

    pub async fn chain_version(
        &self,
        employee: EmployeeId,
        version: i64,
    ) -> StaffingResult<Option<StoredChain>> {
        let row = sqlx::query(SELECT_CHAIN_VERSION)
            .bind(employee.to_string())
            .bind(version)
            .fetch_optional(&self.pool)
            .await?;
        row.map(|r| chain_from_row(employee, &r)).transpose()
    }

    /// Newest first.
    pub async fn chain_history(&self, employee: EmployeeId) -> StaffingResult<Vec<StoredChain>> {
        let rows = sqlx::query(SELECT_CHAIN_HISTORY)
            .bind(employee.to_string())
            .fetch_all(&self.pool)
            .await?;
        rows.iter().map(|r| chain_from_row(employee, r)).collect()
    }

    /// Save `chain` as the next version. `expected_version` is the version the
    /// editor started from (`None` = there was no chain); a mismatch means
    /// someone else saved in between, and nothing is written.
    pub async fn save_chain(
        &self,
        chain: &Chain,
        expected_version: Option<i64>,
        by: &ActingHuman,
        note: &str,
        reverted_from: Option<i64>,
        now: DateTime<Utc>,
    ) -> StaffingResult<StoredChain> {
        let mut tx = self.pool.begin_with(BEGIN_IMMEDIATE).await?;
        let saved = insert_chain_version(
            &mut tx,
            chain,
            Some(expected_version),
            by,
            note,
            reverted_from,
            now,
        )
        .await?;
        tx.commit().await?;
        Ok(saved)
    }

    /// [`Self::save_chain`] together with the owner's choices it needs, in
    /// one transaction: `replace` (ids of active overrides of this employee
    /// that accepted less) are revoked, `choices` are inserted. Either all of
    /// it is written or nothing is.
    #[allow(clippy::too_many_arguments)]
    pub async fn save_chain_with_choices(
        &self,
        chain: &Chain,
        expected_version: Option<i64>,
        by: &ActingHuman,
        note: &str,
        replace: &[String],
        choices: &[UnratedOverride],
        now: DateTime<Utc>,
    ) -> StaffingResult<StoredChain> {
        let mut tx = self.pool.begin_with(BEGIN_IMMEDIATE).await?;
        let saved =
            insert_chain_version(&mut tx, chain, Some(expected_version), by, note, None, now)
                .await?;
        for id in replace {
            let done = sqlx::query(REVOKE_OVERRIDE)
                .bind(&by.user_id)
                .bind(&by.session_id)
                .bind(ts(now))
                .bind("replaced by a newer choice that accepts more")
                .bind(id)
                .bind(chain.employee_id.to_string())
                .execute(&mut *tx)
                .await?;
            if done.rows_affected() == 0 {
                return Err(StaffingError::Conflict(
                    "your earlier choice for this model changed meanwhile; save again".into(),
                ));
            }
        }
        for o in choices {
            write_override(&mut tx, o).await?;
        }
        tx.commit().await?;
        Ok(saved)
    }
}

#[cfg(test)]
mod tests {
    use super::profile_needs;

    #[test]
    fn profile_defaults_follow_the_organisation() {
        assert_eq!(profile_needs("{}").unwrap(), (true, false));
        let p = r#"{"tool_permissions":[],"model_policy":{"requires_tools":false,"requires_vision":true}}"#;
        assert_eq!(profile_needs(p).unwrap(), (false, true));
        let p = r#"{"tool_permissions":["fs.read"],"model_policy":{"requires_tools":false}}"#;
        assert_eq!(profile_needs(p).unwrap(), (true, false));
        assert!(profile_needs("not json").is_err());
    }
}
