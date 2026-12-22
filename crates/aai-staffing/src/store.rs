//! SQLite access for staffing (migration `0042_staffing.sql`).
//!
//! Every read-then-write runs in one `BEGIN IMMEDIATE` transaction. Callers
//! must not run other pool work while one is open: the in-memory test
//! database has a single connection.

use crate::eligibility::UnratedOverride;
use crate::facts::ModelKey;
use crate::tier::{Tier, TierAssignment, TierChange};
use crate::{StaffingError, StaffingResult};
use aai_core::id::EmployeeId;
use aai_storage::{StorageError, parse_ts, ts};
use chrono::{DateTime, SubsecRound, Utc};
use serde::Serialize;
use serde::de::DeserializeOwned;
use sqlx::sqlite::SqliteRow;
use sqlx::{Row, SqlitePool};

use crate::sql::*;

/// `t` at the precision the database keeps (microseconds), so a returned
/// record equals the same record read back.
pub fn stored_time(t: DateTime<Utc>) -> DateTime<Utc> {
    t.trunc_subsecs(6)
}

/// The person behind a change, as stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActingHuman {
    pub user_id: String,
    pub session_id: String,
}

pub(crate) fn corrupt(what: &str, value: &str) -> StaffingError {
    StaffingError::Storage(StorageError::Corrupt(format!("{what} {value:?}")))
}

fn tier_col(s: &str) -> StaffingResult<Tier> {
    Tier::parse(s).ok_or_else(|| corrupt("tier", s))
}

pub(crate) fn employee_col(s: &str) -> StaffingResult<EmployeeId> {
    s.parse().map_err(|_| corrupt("employee id", s))
}

pub(crate) fn opt_ts(v: Option<String>) -> StaffingResult<Option<DateTime<Utc>>> {
    Ok(v.map(|s| parse_ts(&s)).transpose()?)
}

fn override_from_row(r: &SqliteRow) -> StaffingResult<UnratedOverride> {
    Ok(UnratedOverride {
        id: r.try_get("id")?,
        employee_id: employee_col(r.try_get("employee_id")?)?,
        model: ModelKey::new(
            r.try_get::<String, _>("provider")?,
            r.try_get::<String, _>("model_id")?,
        ),
        reason: r.try_get("reason")?,
        granted_by: r.try_get("granted_by_user")?,
        session_id: r.try_get("granted_by_session")?,
        granted_at: parse_ts(r.try_get("granted_at")?)?,
        revoked_at: opt_ts(r.try_get("revoked_at")?)?,
        revoked_by: r.try_get("revoked_by_user")?,
        revoke_reason: r.try_get("revoke_reason")?,
        accepts: match r.try_get::<Option<String>, _>("accepts")? {
            Some(json) => serde_json::from_str(&json)?,
            None => Vec::new(),
        },
    })
}

/// Insert `o` on `conn`; `Conflict` when an active one already exists.
pub(crate) async fn write_override(
    conn: &mut sqlx::SqliteConnection,
    o: &UnratedOverride,
) -> StaffingResult<()> {
    let existing = sqlx::query(SELECT_ACTIVE_OVERRIDE_FOR)
        .bind(o.employee_id.to_string())
        .bind(&o.model.provider)
        .bind(&o.model.model_id)
        .fetch_optional(&mut *conn)
        .await?;
    if existing.is_some() {
        return Err(StaffingError::Conflict(format!(
            "an override for {} is already active",
            o.model
        )));
    }
    sqlx::query(INSERT_OVERRIDE)
        .bind(&o.id)
        .bind(o.employee_id.to_string())
        .bind(&o.model.provider)
        .bind(&o.model.model_id)
        .bind(&o.reason)
        .bind(&o.granted_by)
        .bind(&o.session_id)
        .bind(ts(o.granted_at))
        .bind(
            (!o.accepts.is_empty())
                .then(|| serde_json::to_string(&o.accepts))
                .transpose()?,
        )
        .execute(&mut *conn)
        .await?;
    Ok(())
}

/// Table access for staffing. Cheap to clone.
#[derive(Clone)]
pub struct StaffingStore {
    pub(crate) pool: SqlitePool,
}

impl StaffingStore {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    pub async fn tiers(&self) -> StaffingResult<Vec<TierAssignment>> {
        let rows = sqlx::query(SELECT_TIERS).fetch_all(&self.pool).await?;
        rows.iter()
            .map(|r| {
                Ok(TierAssignment {
                    model: ModelKey::new(
                        r.try_get::<String, _>("provider")?,
                        r.try_get::<String, _>("model_id")?,
                    ),
                    tier: tier_col(r.try_get("tier")?)?,
                    set_by: r.try_get("set_by_user")?,
                    session_id: r.try_get("set_by_session")?,
                    note: r.try_get("note")?,
                    set_at: parse_ts(r.try_get("set_at")?)?,
                })
            })
            .collect()
    }

    /// Set (or, with `Unrated`, clear) a tier and log the change.
    pub async fn set_tier(
        &self,
        model: &ModelKey,
        tier: Tier,
        by: &ActingHuman,
        note: &str,
        now: DateTime<Utc>,
    ) -> StaffingResult<TierChange> {
        let now = stored_time(now);
        let mut tx = self.pool.begin_with(BEGIN_IMMEDIATE).await?;
        let old: Option<String> = sqlx::query(SELECT_TIER)
            .bind(&model.provider)
            .bind(&model.model_id)
            .fetch_optional(&mut *tx)
            .await?
            .map(|r| r.try_get("tier"))
            .transpose()?;
        let old_tier = old.as_deref().map(tier_col).transpose()?;
        if tier == Tier::Unrated {
            sqlx::query(DELETE_TIER)
                .bind(&model.provider)
                .bind(&model.model_id)
                .execute(&mut *tx)
                .await?;
        } else {
            sqlx::query(UPSERT_TIER)
                .bind(&model.provider)
                .bind(&model.model_id)
                .bind(tier.as_str())
                .bind(&by.user_id)
                .bind(&by.session_id)
                .bind(note)
                .bind(ts(now))
                .execute(&mut *tx)
                .await?;
        }
        sqlx::query(INSERT_TIER_LOG)
            .bind(&model.provider)
            .bind(&model.model_id)
            .bind(old_tier.map(Tier::as_str))
            .bind(tier.as_str())
            .bind(&by.user_id)
            .bind(&by.session_id)
            .bind(note)
            .bind(ts(now))
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(TierChange {
            model: model.clone(),
            old_tier,
            new_tier: tier,
            set_by: by.user_id.clone(),
            session_id: by.session_id.clone(),
            note: note.to_string(),
            set_at: now,
        })
    }

    pub async fn tier_log(&self, model: &ModelKey) -> StaffingResult<Vec<TierChange>> {
        let rows = sqlx::query(SELECT_TIER_LOG)
            .bind(&model.provider)
            .bind(&model.model_id)
            .fetch_all(&self.pool)
            .await?;
        rows.iter()
            .map(|r| {
                let old: Option<String> = r.try_get("old_tier")?;
                Ok(TierChange {
                    model: model.clone(),
                    old_tier: old.as_deref().map(tier_col).transpose()?,
                    new_tier: tier_col(r.try_get("new_tier")?)?,
                    set_by: r.try_get("set_by_user")?,
                    session_id: r.try_get("set_by_session")?,
                    note: r.try_get("note")?,
                    set_at: parse_ts(r.try_get("set_at")?)?,
                })
            })
            .collect()
    }

    pub async fn setting<T: DeserializeOwned>(&self, key: &str) -> StaffingResult<Option<T>> {
        let row = sqlx::query(SELECT_SETTING)
            .bind(key)
            .fetch_optional(&self.pool)
            .await?;
        match row {
            Some(r) => Ok(Some(serde_json::from_str(r.try_get("value")?)?)),
            None => Ok(None),
        }
    }

    pub async fn put_setting<T: Serialize>(
        &self,
        key: &str,
        value: &T,
        by: &ActingHuman,
        now: DateTime<Utc>,
    ) -> StaffingResult<()> {
        sqlx::query(UPSERT_SETTING)
            .bind(key)
            .bind(serde_json::to_string(value)?)
            .bind(&by.user_id)
            .bind(&by.session_id)
            .bind(ts(now))
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn active_overrides(&self) -> StaffingResult<Vec<UnratedOverride>> {
        let rows = sqlx::query(SELECT_ACTIVE_OVERRIDES)
            .fetch_all(&self.pool)
            .await?;
        rows.iter().map(override_from_row).collect()
    }

    /// Every override of one employee, revoked ones included.
    pub async fn overrides_of(&self, employee: EmployeeId) -> StaffingResult<Vec<UnratedOverride>> {
        let rows = sqlx::query(SELECT_EMPLOYEE_OVERRIDES)
            .bind(employee.to_string())
            .fetch_all(&self.pool)
            .await?;
        rows.iter().map(override_from_row).collect()
    }

    /// Insert an override; `Conflict` when an active one already exists.
    pub async fn insert_override(&self, o: &UnratedOverride) -> StaffingResult<()> {
        let mut tx = self.pool.begin_with(BEGIN_IMMEDIATE).await?;
        write_override(&mut tx, o).await?;
        tx.commit().await?;
        Ok(())
    }

    pub async fn revoke_override(
        &self,
        employee: EmployeeId,
        id: &str,
        by: &ActingHuman,
        reason: &str,
        now: DateTime<Utc>,
    ) -> StaffingResult<()> {
        let done = sqlx::query(REVOKE_OVERRIDE)
            .bind(&by.user_id)
            .bind(&by.session_id)
            .bind(ts(now))
            .bind(reason)
            .bind(id)
            .bind(employee.to_string())
            .execute(&self.pool)
            .await?;
        if done.rows_affected() == 0 {
            return Err(StaffingError::NotFound(format!(
                "no active override {id} for this employee"
            )));
        }
        Ok(())
    }
}
