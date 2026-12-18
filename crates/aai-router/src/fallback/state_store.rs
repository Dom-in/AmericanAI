//! Persistence for per-employee fallback state (table
//! `router_fallback_state`, migration 0035).
//!
//! Read-then-write runs in one `BEGIN IMMEDIATE` transaction; nothing else may
//! use the pool meanwhile (the in-memory test database has one connection).

use super::breaker::{parse_provider, provider_name};
use super::chain::ChainTarget;
use crate::request::ModelRef;
use aai_core::id::{AccountId, EmployeeId};
use aai_storage::{StorageError, parse_ts, ts};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::{Row, SqliteConnection, SqlitePool};

const BEGIN_IMMEDIATE: &str = "BEGIN IMMEDIATE";
const SELECT_STATE: &str = "SELECT preferred_model, preferred_provider, preferred_account_id,
            current_account_id, current_model, since, reason, updated_at
     FROM router_fallback_state WHERE employee_id = ?";
const UPSERT_STATE: &str = "INSERT INTO router_fallback_state
       (employee_id, preferred_model, preferred_provider, preferred_account_id,
        current_account_id, current_model, since, reason, updated_at)
     VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)
     ON CONFLICT(employee_id) DO UPDATE SET
       preferred_model = excluded.preferred_model, preferred_provider = excluded.preferred_provider,
       preferred_account_id = excluded.preferred_account_id,
       current_account_id = excluded.current_account_id, current_model = excluded.current_model,
       since = excluded.since, reason = excluded.reason, updated_at = excluded.updated_at";
const UPDATE_CURRENT: &str = "UPDATE router_fallback_state
     SET current_account_id = ?, current_model = ?, updated_at = ? WHERE employee_id = ?";
const DELETE_STATE: &str = "DELETE FROM router_fallback_state WHERE employee_id = ?";

/// An employee working on a backup because the preferred option could not be
/// used. Shown in the UI as "on fallback since `since`: `reason`".
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FallbackState {
    pub employee_id: EmployeeId,
    /// The chain's first step when the fallback began (provider resolved).
    pub preferred: ChainTarget,
    /// The option the employee is using now.
    pub current: ModelRef,
    pub since: DateTime<Utc>,
    /// Why the preferred option could not be used when the fallback began.
    pub reason: String,
    pub updated_at: DateTime<Utc>,
}

/// What a fallback decision changed.
#[derive(Debug, Clone, PartialEq)]
pub enum StateChange {
    /// The employee just left the preferred option.
    Entered(FallbackState),
    /// Still on a fallback; `previous` is the option used before this decision.
    Continued {
        state: FallbackState,
        previous: ModelRef,
    },
}

/// Table access for fallback state. Cheap to clone.
#[derive(Clone)]
pub struct StateStore {
    pool: SqlitePool,
}

impl StateStore {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    pub async fn get(&self, employee: EmployeeId) -> Result<Option<FallbackState>, StorageError> {
        let mut conn = self.pool.acquire().await?;
        read(&mut conn, employee).await
    }

    /// Record that `employee` is served by `current` instead of `preferred`.
    /// Keeps `since` and `reason` while the preferred option is unchanged.
    pub async fn note_fallback(
        &self,
        employee: EmployeeId,
        preferred: &ChainTarget,
        current: &ModelRef,
        reason: &str,
        now: DateTime<Utc>,
    ) -> Result<StateChange, StorageError> {
        // Stored timestamps keep microseconds: return the same value that a
        // later read gives back, so `since` compares equal across calls.
        let now = chrono::SubsecRound::trunc_subsecs(now, 6);
        let mut tx = self.pool.begin_with(BEGIN_IMMEDIATE).await?;
        let change = match read(&mut tx, employee).await? {
            Some(state) if state.preferred == *preferred => {
                sqlx::query(UPDATE_CURRENT)
                    .bind(current.account_id.to_string())
                    .bind(&current.model_id)
                    .bind(ts(now))
                    .bind(employee.to_string())
                    .execute(&mut *tx)
                    .await?;
                StateChange::Continued {
                    previous: state.current.clone(),
                    state: FallbackState {
                        current: current.clone(),
                        updated_at: now,
                        ..state
                    },
                }
            }
            // New, or the owner changed the preferred option: start afresh.
            _ => {
                sqlx::query(UPSERT_STATE)
                    .bind(employee.to_string())
                    .bind(preferred.model_id.as_deref())
                    .bind(preferred.provider.map(provider_name))
                    .bind(preferred.account_id.map(|a| a.to_string()))
                    .bind(current.account_id.to_string())
                    .bind(&current.model_id)
                    .bind(ts(now))
                    .bind(reason)
                    .bind(ts(now))
                    .execute(&mut *tx)
                    .await?;
                StateChange::Entered(FallbackState {
                    employee_id: employee,
                    preferred: preferred.clone(),
                    current: current.clone(),
                    since: now,
                    reason: reason.to_string(),
                    updated_at: now,
                })
            }
        };
        tx.commit().await?;
        Ok(change)
    }

    /// Remove the employee's fallback unless `keep` says it still applies.
    /// Returns the removed state.
    pub async fn end_unless(
        &self,
        employee: EmployeeId,
        keep: impl FnOnce(&FallbackState) -> bool,
    ) -> Result<Option<FallbackState>, StorageError> {
        let mut tx = self.pool.begin_with(BEGIN_IMMEDIATE).await?;
        let removed = match read(&mut tx, employee).await? {
            Some(state) if !keep(&state) => {
                sqlx::query(DELETE_STATE)
                    .bind(employee.to_string())
                    .execute(&mut *tx)
                    .await?;
                Some(state)
            }
            _ => None,
        };
        tx.commit().await?;
        Ok(removed)
    }
}

async fn read(
    conn: &mut SqliteConnection,
    employee: EmployeeId,
) -> Result<Option<FallbackState>, StorageError> {
    let Some(r) = sqlx::query(SELECT_STATE)
        .bind(employee.to_string())
        .fetch_optional(&mut *conn)
        .await?
    else {
        return Ok(None);
    };
    let provider: Option<String> = r.get("preferred_provider");
    let preferred_account: Option<String> = r.get("preferred_account_id");
    let current_account: String = r.get("current_account_id");
    Ok(Some(FallbackState {
        employee_id: employee,
        preferred: ChainTarget {
            model_id: r.get("preferred_model"),
            provider: provider
                .map(|p| {
                    parse_provider(&p)
                        .ok_or_else(|| StorageError::Corrupt(format!("provider {p:?}")))
                })
                .transpose()?,
            account_id: preferred_account.as_deref().map(parse_id).transpose()?,
        },
        current: ModelRef::new(
            parse_id(&current_account)?,
            r.get::<String, _>("current_model"),
        ),
        since: parse_ts(r.get("since"))?,
        reason: r.get("reason"),
        updated_at: parse_ts(r.get("updated_at"))?,
    }))
}

fn parse_id(s: &str) -> Result<AccountId, StorageError> {
    s.parse()
        .map_err(|_| StorageError::Corrupt(format!("account id {s:?}")))
}

#[cfg(test)]
#[path = "state_store_tests.rs"]
mod tests;
