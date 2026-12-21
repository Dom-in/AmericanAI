//! Persistence for circuit breakers (table `router_breakers`, migration 0035).
//!
//! Read-then-write runs in one `BEGIN IMMEDIATE` transaction, so two
//! concurrent failures cannot both read the same count. Nothing else may use
//! the pool while such a transaction is open: the in-memory test database has
//! a single connection and would wait forever.

use super::breaker::{
    self, AfterSuccess, Breaker, BreakerConfig, BreakerScope, Wait, effects, parse_provider,
    provider_name,
};
use super::failure::{FailureKind, FailureReport};
use aai_core::id::AccountId;
use aai_gateway::ProviderKind;
use aai_storage::{StorageError, parse_ts, ts};
use chrono::{DateTime, Utc};
use sqlx::{Row, SqlitePool};

const BEGIN_IMMEDIATE: &str = "BEGIN IMMEDIATE";
const SELECT_ALL: &str = "SELECT scope, scope_key, account_id, model_id, provider, state, failures, until, trials, needs_owner, reason, message, retry_after_ms, updated_at
     FROM router_breakers ORDER BY scope, scope_key";
const SELECT_ONE: &str = "SELECT scope, scope_key, account_id, model_id, provider, state, failures, until, trials, needs_owner, reason, message, retry_after_ms, updated_at
     FROM router_breakers WHERE scope = ? AND scope_key = ?";
const UPSERT: &str = "INSERT INTO router_breakers
       (scope, scope_key, account_id, model_id, provider, state, failures, until, trials, needs_owner, reason, message, retry_after_ms, updated_at)
     VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
     ON CONFLICT(scope, scope_key) DO UPDATE SET
       state = excluded.state, failures = excluded.failures, until = excluded.until,
       trials = excluded.trials, needs_owner = excluded.needs_owner, reason = excluded.reason,
       message = excluded.message, retry_after_ms = excluded.retry_after_ms,
       updated_at = excluded.updated_at";
const SET_TRIALS: &str =
    "UPDATE router_breakers SET trials = ?, updated_at = ? WHERE scope = ? AND scope_key = ?";
/// A success closes the model's, its account's and its provider's breakers.
const DELETE_AFTER_SUCCESS: &str = "DELETE FROM router_breakers
     WHERE (scope = 'model' AND scope_key = ?) OR (scope = 'account' AND scope_key = ?)
        OR (scope = 'provider' AND scope_key = ?)";
/// Only the row that was read: a failure recorded meanwhile stands.
const DELETE_SEEN: &str =
    "DELETE FROM router_breakers WHERE scope = 'account' AND scope_key = ? AND updated_at = ?";
const HALF_OPEN_SEEN: &str = "UPDATE router_breakers
     SET until = ?, trials = 0, needs_owner = 0, updated_at = ?
     WHERE scope = 'account' AND scope_key = ? AND updated_at = ?";
const HALF_OPEN_ACCOUNT: &str = "UPDATE router_breakers
     SET until = ?, trials = 0, needs_owner = 0, updated_at = ?
     WHERE account_id = ? AND state = 'open'";
const DELETE_ACCOUNT: &str = "DELETE FROM router_breakers WHERE account_id = ?";

/// Table access for breakers. Cheap to clone.
#[derive(Clone)]
pub struct BreakerStore {
    pool: SqlitePool,
}

impl BreakerStore {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    /// Every breaker row (closed ones are still counting failures).
    pub async fn all(&self) -> Result<Vec<Breaker>, StorageError> {
        let rows = sqlx::query(SELECT_ALL).fetch_all(&self.pool).await?;
        rows.iter().map(from_row).collect()
    }

    /// Count a failure of `model` on `account` against every breaker its kind
    /// affects. Returns the rows as written. `unit` (in `0..1`) drives jitter.
    #[allow(clippy::too_many_arguments)]
    pub async fn record_failure(
        &self,
        account: AccountId,
        provider: ProviderKind,
        model: &str,
        failure: &FailureReport,
        now: DateTime<Utc>,
        cfg: &BreakerConfig,
        unit: f64,
    ) -> Result<Vec<Breaker>, StorageError> {
        let effects = effects(failure.kind, cfg);
        if effects.is_empty() {
            return Ok(vec![]);
        }
        let stale_after = chrono::Duration::from_std(cfg.max).unwrap_or(chrono::Duration::MAX);
        let retry_after_ms = failure
            .retry_after
            .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX));
        let mut tx = self.pool.begin_with(BEGIN_IMMEDIATE).await?;
        let mut written = Vec::with_capacity(effects.len());
        for effect in effects {
            let key = Breaker::key(effect.scope, account, provider, model);
            let previous = sqlx::query(SELECT_ONE)
                .bind(effect.scope.as_str())
                .bind(&key)
                .fetch_optional(&mut *tx)
                .await?
                .map(|r| from_row(&r))
                .transpose()?
                // A row untouched for longer than the back-off cap is stale.
                .filter(|p| {
                    p.needs_owner
                        || now.signed_duration_since(p.until.unwrap_or(p.updated_at)) <= stale_after
                });
            let failures = previous
                .as_ref()
                .map_or(0, |p| p.failures)
                .saturating_add(1);
            let tripped =
                failures >= effect.threshold || previous.as_ref().is_some_and(|p| p.tripped);
            let needs_owner = tripped
                && (effect.wait == Wait::Owner || previous.as_ref().is_some_and(|p| p.needs_owner));
            let until = if tripped && !needs_owner {
                let opened = failures.saturating_sub(effect.threshold).saturating_add(1);
                breaker::open_for(effect.wait, opened, failure.retry_after, unit, cfg)
                    .map(|d| breaker::add(now, d))
            } else {
                None
            };
            let row = Breaker {
                scope: effect.scope,
                account_id: (effect.scope != BreakerScope::Provider).then_some(account),
                model_id: (effect.scope == BreakerScope::Model).then(|| model.to_string()),
                provider,
                tripped,
                failures,
                until,
                trials: 0,
                needs_owner,
                reason: failure.kind,
                message: failure.message.clone(),
                retry_after_ms,
                updated_at: now,
            };
            sqlx::query(UPSERT)
                .bind(row.scope.as_str())
                .bind(&key)
                .bind(row.account_id.map(|a| a.to_string()))
                .bind(row.model_id.as_deref())
                .bind(provider_name(provider))
                .bind(if tripped { "open" } else { "closed" })
                .bind(i64::from(failures))
                .bind(until.map(ts))
                .bind(0i64)
                .bind(i64::from(needs_owner))
                .bind(failure.kind.as_str())
                .bind(&failure.message)
                .bind(retry_after_ms.map(|ms| i64::try_from(ms).unwrap_or(i64::MAX)))
                .bind(ts(now))
                .execute(&mut *tx)
                .await?;
            written.push(row);
        }
        tx.commit().await?;
        Ok(written)
    }

    /// Take one half-open trial for `breaker`. `false` when none is left (or
    /// the breaker is open again). A closed or missing breaker always admits.
    pub async fn claim_trial(
        &self,
        scope: BreakerScope,
        key: &str,
        now: DateTime<Utc>,
        cfg: &BreakerConfig,
    ) -> Result<bool, StorageError> {
        let mut tx = self.pool.begin_with(BEGIN_IMMEDIATE).await?;
        let current = sqlx::query(SELECT_ONE)
            .bind(scope.as_str())
            .bind(key)
            .fetch_optional(&mut *tx)
            .await?
            .map(|r| from_row(&r))
            .transpose()?;
        let admitted = match current {
            None => true,
            Some(b) => match b.phase(now) {
                breaker::BreakerPhase::Closed => true,
                breaker::BreakerPhase::Open => false,
                breaker::BreakerPhase::HalfOpen if b.trials_left(now, cfg) > 0 => {
                    let used = cfg.half_open_trials - b.trials_left(now, cfg);
                    sqlx::query(SET_TRIALS)
                        .bind(i64::from(used + 1))
                        .bind(ts(now))
                        .bind(scope.as_str())
                        .bind(key)
                        .execute(&mut *tx)
                        .await?;
                    true
                }
                breaker::BreakerPhase::HalfOpen => false,
            },
        };
        tx.commit().await?;
        Ok(admitted)
    }

    /// A request succeeded: close the model's, account's and provider's breakers.
    pub async fn record_success(
        &self,
        account: AccountId,
        provider: ProviderKind,
        model: &str,
    ) -> Result<(), StorageError> {
        sqlx::query(DELETE_AFTER_SUCCESS)
            .bind(Breaker::key(BreakerScope::Model, account, provider, model))
            .bind(account.to_string())
            .bind(provider_name(provider))
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// A successful request to the account made `breaker` out of date.
    pub async fn account_succeeded(
        &self,
        breaker: &Breaker,
        now: DateTime<Utc>,
    ) -> Result<(), StorageError> {
        let Some(account) = breaker.account_id.map(|a| a.to_string()) else {
            return Ok(());
        };
        let query = match breaker.after_account_success() {
            AfterSuccess::Keep => return Ok(()),
            AfterSuccess::Close => sqlx::query(DELETE_SEEN),
            AfterSuccess::OneTrial => sqlx::query(HALF_OPEN_SEEN).bind(ts(now)).bind(ts(now)),
        };
        query
            .bind(account)
            .bind(ts(breaker.updated_at))
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// The account's key or address changed: what was open may be tried by
    /// one real request each. Nothing is taken as healthy yet.
    pub async fn half_open_account(
        &self,
        account: AccountId,
        now: DateTime<Utc>,
    ) -> Result<(), StorageError> {
        sqlx::query(HALF_OPEN_ACCOUNT)
            .bind(ts(now))
            .bind(ts(now))
            .bind(account.to_string())
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// The owner acted on the account (new key, topped-up credit).
    pub async fn clear_account(&self, account: AccountId) -> Result<(), StorageError> {
        sqlx::query(DELETE_ACCOUNT)
            .bind(account.to_string())
            .execute(&self.pool)
            .await?;
        Ok(())
    }
}

fn from_row(r: &sqlx::sqlite::SqliteRow) -> Result<Breaker, StorageError> {
    let corrupt =
        |what: &str, v: &str| StorageError::Corrupt(format!("router breaker {what} {v:?}"));
    let scope: String = r.get("scope");
    let provider: String = r.get("provider");
    let state: String = r.get("state");
    let reason: String = r.get("reason");
    let account: Option<String> = r.get("account_id");
    let until: Option<String> = r.get("until");
    let count = |name: &str| -> Result<u32, StorageError> {
        let v: i64 = r.get(name);
        u32::try_from(v).map_err(|_| corrupt(name, &v.to_string()))
    };
    let retry_after_ms: Option<i64> = r.get("retry_after_ms");
    Ok(Breaker {
        scope: BreakerScope::parse(&scope).ok_or_else(|| corrupt("scope", &scope))?,
        account_id: account
            .map(|a| a.parse().map_err(|_| corrupt("account", &a)))
            .transpose()?,
        model_id: r.get("model_id"),
        provider: parse_provider(&provider).ok_or_else(|| corrupt("provider", &provider))?,
        tripped: match state.as_str() {
            "open" => true,
            "closed" => false,
            _ => return Err(corrupt("state", &state)),
        },
        failures: count("failures")?,
        until: until.as_deref().map(parse_ts).transpose()?,
        trials: count("trials")?,
        needs_owner: r.get::<i64, _>("needs_owner") != 0,
        reason: FailureKind::parse(&reason).ok_or_else(|| corrupt("reason", &reason))?,
        message: r.get("message"),
        retry_after_ms: retry_after_ms
            .map(|ms| u64::try_from(ms).map_err(|_| corrupt("retry_after_ms", &ms.to_string())))
            .transpose()?,
        updated_at: parse_ts(r.get("updated_at"))?,
    })
}

#[cfg(test)]
#[path = "breaker_store_tests.rs"]
mod tests;
