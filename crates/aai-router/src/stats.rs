//! Performance intelligence: what actually happened when a model was given a
//! kind of work.
//!
//! Two sources feed one row per (account, model, task kind):
//!
//! * the router records every attempt that reached a provider (success,
//!   latency, tokens, cost), and
//! * the task engine reports later whether the work the model produced passed
//!   verification ([`StatsRepo::record_task_outcome`]).
//!
//! Scoring only trusts a row once it has enough samples, and smooths rates
//! towards a neutral prior, so one lucky call cannot dominate routing.

use crate::request::{ModelRef, normalize_task_kind};
use aai_core::id::AccountId;
use aai_storage::{StorageError, parse_ts, ts};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::{Row, SqlitePool};

/// Outcome of one request attempt, as measured by the router.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct RequestOutcome {
    pub success: bool,
    pub latency_ms: u64,
    /// Provider-reported token counts; `None` when not reported.
    pub input_tokens: Option<u32>,
    pub output_tokens: Option<u32>,
    /// `None` when pricing or token counts are unknown. Never guessed.
    pub cost_usd: Option<f64>,
}

/// Accumulated measurements for one model on one kind of work.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModelStats {
    pub account_id: AccountId,
    pub model_id: String,
    pub task_kind: String,
    pub requests: u64,
    pub successes: u64,
    /// Summed over successful requests only.
    pub total_latency_ms: u64,
    pub input_tokens: u64,
    pub output_tokens: u64,
    /// Sum of the costs that were known.
    pub known_cost_usd: f64,
    /// Work later confirmed good / bad by the task engine.
    pub verified_passes: u64,
    pub verified_failures: u64,
    pub updated_at: DateTime<Utc>,
}

impl ModelStats {
    /// Raw share of requests that succeeded; `None` before the first request.
    pub fn success_rate(&self) -> Option<f64> {
        (self.requests > 0).then(|| self.successes as f64 / self.requests as f64)
    }

    /// Mean latency of successful requests; `None` before the first success.
    pub fn avg_latency_ms(&self) -> Option<f64> {
        (self.successes > 0).then(|| self.total_latency_ms as f64 / self.successes as f64)
    }

    pub fn verified_total(&self) -> u64 {
        self.verified_passes + self.verified_failures
    }

    /// Raw share of verified work that passed; `None` without feedback.
    pub fn verified_pass_rate(&self) -> Option<f64> {
        let total = self.verified_total();
        (total > 0).then(|| self.verified_passes as f64 / total as f64)
    }

    /// Success rate pulled towards 0.5 by `prior_strength` pseudo-samples:
    /// `(successes + 0.5 * k) / (requests + k)`. With few samples this stays
    /// near neutral; with many it approaches the measured rate.
    pub fn smoothed_success_rate(&self, prior_strength: f64) -> f64 {
        smoothed(self.successes, self.requests, prior_strength)
    }

    /// Verified pass rate with the same smoothing.
    pub fn smoothed_verified_rate(&self, prior_strength: f64) -> f64 {
        smoothed(self.verified_passes, self.verified_total(), prior_strength)
    }
}

fn smoothed(hits: u64, total: u64, prior_strength: f64) -> f64 {
    let k = prior_strength.max(0.0);
    let denominator = total as f64 + k;
    if denominator <= 0.0 {
        0.5
    } else {
        (hits as f64 + 0.5 * k) / denominator
    }
}

/// Persistence for [`ModelStats`] (table `router_model_stats`).
#[derive(Clone)]
pub struct StatsRepo {
    pool: SqlitePool,
}

impl StatsRepo {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    /// Add one request attempt to the model's running totals.
    pub async fn record_request(
        &self,
        model: &ModelRef,
        task_kind: &str,
        outcome: &RequestOutcome,
    ) -> Result<(), StorageError> {
        let ok = outcome.success;
        let latency = if ok {
            i64::try_from(outcome.latency_ms).unwrap_or(i64::MAX)
        } else {
            0
        };
        let tokens = |t: Option<u32>| if ok { t.map_or(0, i64::from) } else { 0 };
        sqlx::query(
            "INSERT INTO router_model_stats
               (account_id, model_id, task_kind, requests, successes, total_latency_ms, input_tokens, output_tokens, known_cost_usd, updated_at)
             VALUES (?, ?, ?, 1, ?, ?, ?, ?, ?, ?)
             ON CONFLICT(account_id, model_id, task_kind) DO UPDATE SET
               requests = requests + 1,
               successes = successes + excluded.successes,
               total_latency_ms = total_latency_ms + excluded.total_latency_ms,
               input_tokens = input_tokens + excluded.input_tokens,
               output_tokens = output_tokens + excluded.output_tokens,
               known_cost_usd = known_cost_usd + excluded.known_cost_usd,
               updated_at = excluded.updated_at",
        )
        .bind(model.account_id.to_string())
        .bind(&model.model_id)
        .bind(normalize_task_kind(task_kind))
        .bind(i64::from(ok))
        .bind(latency)
        .bind(tokens(outcome.input_tokens))
        .bind(tokens(outcome.output_tokens))
        .bind(outcome.cost_usd.unwrap_or(0.0))
        .bind(ts(aai_core::now()))
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Feedback from the task engine: did work produced by this model for this
    /// kind of task pass verification?
    pub async fn record_task_outcome(
        &self,
        model: &ModelRef,
        task_kind: &str,
        verified_success: bool,
    ) -> Result<(), StorageError> {
        let (pass, fail) = if verified_success {
            (1i64, 0i64)
        } else {
            (0, 1)
        };
        sqlx::query(
            "INSERT INTO router_model_stats (account_id, model_id, task_kind, verified_passes, verified_failures, updated_at)
             VALUES (?, ?, ?, ?, ?, ?)
             ON CONFLICT(account_id, model_id, task_kind) DO UPDATE SET
               verified_passes = verified_passes + excluded.verified_passes,
               verified_failures = verified_failures + excluded.verified_failures,
               updated_at = excluded.updated_at",
        )
        .bind(model.account_id.to_string())
        .bind(&model.model_id)
        .bind(normalize_task_kind(task_kind))
        .bind(pass)
        .bind(fail)
        .bind(ts(aai_core::now()))
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Statistics for one task kind, or for all of them with `None`.
    /// Ordered by task kind, then most-used model first.
    pub async fn list(&self, task_kind: Option<&str>) -> Result<Vec<ModelStats>, StorageError> {
        let rows = sqlx::query(
            "SELECT account_id, model_id, task_kind, requests, successes, total_latency_ms, input_tokens, output_tokens,
                    known_cost_usd, verified_passes, verified_failures, updated_at
             FROM router_model_stats WHERE (?1 IS NULL OR task_kind = ?1)
             ORDER BY task_kind, requests DESC, account_id, model_id",
        )
        .bind(task_kind.map(normalize_task_kind))
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(from_row).collect()
    }
}

fn from_row(r: &sqlx::sqlite::SqliteRow) -> Result<ModelStats, StorageError> {
    let account: String = r.get("account_id");
    let count = |name: &str| -> Result<u64, StorageError> {
        let v: i64 = r.get(name);
        u64::try_from(v).map_err(|_| {
            StorageError::Corrupt(format!("router_model_stats.{name} is negative: {v}"))
        })
    };
    Ok(ModelStats {
        account_id: account
            .parse()
            .map_err(|_| StorageError::Corrupt(format!("account id {account}")))?,
        model_id: r.get("model_id"),
        task_kind: r.get("task_kind"),
        requests: count("requests")?,
        successes: count("successes")?,
        total_latency_ms: count("total_latency_ms")?,
        input_tokens: count("input_tokens")?,
        output_tokens: count("output_tokens")?,
        known_cost_usd: r.get("known_cost_usd"),
        verified_passes: count("verified_passes")?,
        verified_failures: count("verified_failures")?,
        updated_at: parse_ts(r.get("updated_at"))?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use aai_storage::Db;

    /// Stats rows reference an account, so tests need a real one.
    async fn db_with_account() -> (Db, AccountId) {
        let db = Db::open_in_memory().await.unwrap();
        let id = AccountId::new();
        sqlx::query("INSERT INTO provider_accounts (id, provider, display_name, auth_method, created_at, updated_at) VALUES (?, 'mock', 'a', 'none', ?, ?)")
            .bind(id.to_string())
            .bind(ts(aai_core::now()))
            .bind(ts(aai_core::now()))
            .execute(db.pool())
            .await
            .unwrap();
        (db, id)
    }

    #[tokio::test]
    async fn requests_and_verification_accumulate_per_task_kind() {
        let (db, account) = db_with_account().await;
        let repo = StatsRepo::new(db.pool().clone());
        let m = ModelRef::new(account, "m1");
        let ok = RequestOutcome {
            success: true,
            latency_ms: 100,
            input_tokens: Some(10),
            output_tokens: Some(5),
            cost_usd: Some(0.5),
        };
        repo.record_request(&m, "Research", &ok).await.unwrap();
        repo.record_request(
            &m,
            "research",
            &RequestOutcome {
                latency_ms: 300,
                cost_usd: None,
                ..ok
            },
        )
        .await
        .unwrap();
        repo.record_request(
            &m,
            "research",
            &RequestOutcome {
                success: false,
                latency_ms: 9_999,
                ..Default::default()
            },
        )
        .await
        .unwrap();
        repo.record_request(&m, "coding", &ok).await.unwrap();
        repo.record_task_outcome(&m, "research", true)
            .await
            .unwrap();
        repo.record_task_outcome(&m, "research", false)
            .await
            .unwrap();

        let research = repo.list(Some(" RESEARCH ")).await.unwrap();
        assert_eq!(research.len(), 1);
        let s = &research[0];
        assert_eq!((s.requests, s.successes), (3, 2));
        assert_eq!(
            s.total_latency_ms, 400,
            "failed requests do not count towards latency"
        );
        assert_eq!(s.avg_latency_ms(), Some(200.0));
        assert_eq!((s.input_tokens, s.output_tokens), (20, 10));
        assert_eq!(s.known_cost_usd, 0.5);
        assert_eq!((s.verified_passes, s.verified_failures), (1, 1));
        assert_eq!(s.verified_pass_rate(), Some(0.5));
        assert_eq!(repo.list(None).await.unwrap().len(), 2);
    }

    #[tokio::test]
    async fn verification_feedback_can_arrive_before_any_recorded_request() {
        let (db, account) = db_with_account().await;
        let repo = StatsRepo::new(db.pool().clone());
        repo.record_task_outcome(&ModelRef::new(account, "m"), "x", true)
            .await
            .unwrap();
        let s = &repo.list(Some("x")).await.unwrap()[0];
        assert_eq!((s.requests, s.verified_passes), (0, 1));
        assert_eq!(s.success_rate(), None);
        assert_eq!(s.avg_latency_ms(), None);
    }

    #[test]
    fn smoothing_keeps_small_samples_near_neutral() {
        let mut s = ModelStats {
            account_id: AccountId::new(),
            model_id: "m".into(),
            task_kind: "x".into(),
            requests: 1,
            successes: 1,
            total_latency_ms: 0,
            input_tokens: 0,
            output_tokens: 0,
            known_cost_usd: 0.0,
            verified_passes: 0,
            verified_failures: 0,
            updated_at: aai_core::now(),
        };
        let one_lucky_call = s.smoothed_success_rate(5.0);
        assert!(one_lucky_call < 0.6, "{one_lucky_call}");
        s.requests = 200;
        s.successes = 200;
        assert!(s.smoothed_success_rate(5.0) > 0.98);
        assert_eq!(s.smoothed_verified_rate(5.0), 0.5, "no feedback is neutral");
    }
}
