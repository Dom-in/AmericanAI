//! Circuit breakers per model-on-account, per account and per provider.
//!
//! Pure rules; persistence is in [`super::breaker_store`].
//!
//! * **Closed**: requests flow; consecutive failures are counted.
//! * **Open**: nothing is sent until `until`. Opens when the failure count
//!   reaches the scope's threshold for that failure kind.
//! * **Half-open**: `until` has passed. Up to
//!   [`BreakerConfig::half_open_trials`] real requests may go through; the
//!   first success closes the breaker, the first failure re-opens it with a
//!   longer back-off. No synthetic probe is ever sent.
//!
//! How each [`FailureKind`] is treated ([`effects`]):
//!
//! | Kind | Model on account | Account | Provider |
//! |------|------------------|---------|----------|
//! | rate limit | opens: `retry_after`, else back-off | counts | - |
//! | usage limit | - | opens: `retry_after`, else the long usage-limit wait | - |
//! | auth | - | opens until the owner acts | - |
//! | outage | opens: back-off with jitter | counts | counts |
//! | network | opens: short back-off with jitter | counts | counts |
//! | local server down | - | opens: short back-off with jitter | - |
//! | model unavailable | opens: back-off | - | - |
//! | context too long, invalid request | - | - | - |

use super::failure::FailureKind;
use aai_core::id::AccountId;
use aai_gateway::ProviderKind;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::time::Duration;

/// Breaker tunables. Back-off defaults match the gateway's account back-off
/// (15 s doubling to 15 min); the usage-limit wait matches the gateway's
/// quota cooldown, since providers do not say when a quota resets.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BreakerConfig {
    pub base: Duration,
    pub max: Duration,
    /// Back-off for network failures, which usually clear quickly.
    pub network_base: Duration,
    pub network_max: Duration,
    /// Rest after a usage limit or exhausted credits when no `retry_after` is given.
    pub usage_limit_wait: Duration,
    /// Upper bound on a provider-requested wait, against malformed headers.
    pub max_provider_wait: Duration,
    /// Random extra wait for outage and network back-off (0.2 = up to +20%).
    pub jitter: f64,
    /// Consecutive transient failures that open an account's breaker.
    pub account_threshold: u32,
    /// Consecutive outage or network failures, across the provider's
    /// accounts, that open the provider's breaker.
    pub provider_threshold: u32,
    /// Real requests let through while half-open.
    pub half_open_trials: u32,
}

impl Default for BreakerConfig {
    fn default() -> Self {
        Self {
            base: Duration::from_secs(15),
            max: Duration::from_secs(15 * 60),
            network_base: Duration::from_secs(2),
            network_max: Duration::from_secs(60),
            usage_limit_wait: Duration::from_secs(3600),
            max_provider_wait: Duration::from_secs(24 * 3600),
            jitter: 0.2,
            account_threshold: 3,
            provider_threshold: 5,
            half_open_trials: 1,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BreakerScope {
    Model,
    Account,
    Provider,
}

impl BreakerScope {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Model => "model",
            Self::Account => "account",
            Self::Provider => "provider",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        [Self::Model, Self::Account, Self::Provider]
            .into_iter()
            .find(|x| x.as_str() == s)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BreakerPhase {
    Closed,
    Open,
    HalfOpen,
}

/// One persisted breaker.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Breaker {
    pub scope: BreakerScope,
    /// `None` for a provider breaker.
    pub account_id: Option<AccountId>,
    /// Model scope only.
    pub model_id: Option<String>,
    pub provider: ProviderKind,
    /// `true` once the threshold was reached (open or half-open).
    pub tripped: bool,
    pub failures: u32,
    /// End of the open period; `None` while closed or when the owner must act.
    pub until: Option<DateTime<Utc>>,
    pub trials: u32,
    /// Stays open until the owner acts (rejected credentials).
    pub needs_owner: bool,
    pub reason: FailureKind,
    pub message: String,
    pub retry_after_ms: Option<u64>,
    pub updated_at: DateTime<Utc>,
}

impl Breaker {
    pub fn phase(&self, now: DateTime<Utc>) -> BreakerPhase {
        if !self.tripped {
            return BreakerPhase::Closed;
        }
        match self.until {
            Some(until) if !self.needs_owner && until <= now => BreakerPhase::HalfOpen,
            _ => BreakerPhase::Open,
        }
    }

    /// Whether a request may be sent now (a half-open breaker admits only
    /// its remaining trials).
    pub fn admits(&self, now: DateTime<Utc>, cfg: &BreakerConfig) -> bool {
        match self.phase(now) {
            BreakerPhase::Closed => true,
            BreakerPhase::Open => false,
            BreakerPhase::HalfOpen => self.trials_left(now, cfg) > 0,
        }
    }

    /// Half-open trials still to be had. A trial that never reported back
    /// (cancelled, or the app closed meanwhile) lapses after
    /// [`BreakerConfig::max`], so it cannot hold the account for good.
    pub fn trials_left(&self, now: DateTime<Utc>, cfg: &BreakerConfig) -> u32 {
        if now >= add(self.updated_at, cfg.max) {
            return cfg.half_open_trials;
        }
        cfg.half_open_trials.saturating_sub(self.trials)
    }

    /// What a successful request to the account, seen by the gateway after
    /// this breaker opened (a connection test, a chat), says about it.
    pub fn after_account_success(&self) -> AfterSuccess {
        if self.scope != BreakerScope::Account || !self.tripped {
            return AfterSuccess::Keep;
        }
        match self.reason {
            // The test may only list models, which an account out of credit
            // can still do: let one real request decide.
            FailureKind::UsageLimit | FailureKind::RateLimited => AfterSuccess::OneTrial,
            _ => AfterSuccess::Close,
        }
    }

    /// Whether this breaker guards `model` on `account` of `provider`.
    pub fn covers(&self, account: AccountId, provider: ProviderKind, model: &str) -> bool {
        match self.scope {
            BreakerScope::Model => {
                self.account_id == Some(account) && self.model_id.as_deref() == Some(model)
            }
            BreakerScope::Account => self.account_id == Some(account),
            BreakerScope::Provider => self.provider == provider,
        }
    }

    /// The row key for a scope.
    pub fn key(
        scope: BreakerScope,
        account: AccountId,
        provider: ProviderKind,
        model: &str,
    ) -> String {
        match scope {
            BreakerScope::Model => format!("{account}/{model}"),
            BreakerScope::Account => account.to_string(),
            BreakerScope::Provider => provider_name(provider),
        }
    }
}

/// See [`Breaker::after_account_success`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AfterSuccess {
    Keep,
    OneTrial,
    Close,
}

/// How long an opened breaker rests.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Wait {
    /// Exponential from `base` to `max`, optionally with jitter.
    Backoff {
        base: Duration,
        max: Duration,
        jitter: bool,
    },
    /// The usage-limit wait.
    Long,
    /// Until the owner acts.
    Owner,
}

/// One consequence of a failure for one breaker scope.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Effect {
    pub scope: BreakerScope,
    /// Consecutive failures that open the breaker (1 = at once).
    pub threshold: u32,
    pub wait: Wait,
}

/// Which breakers a failure of `kind` counts against. See the module table.
pub fn effects(kind: FailureKind, cfg: &BreakerConfig) -> Vec<Effect> {
    use BreakerScope::*;
    let backoff = |jitter| Wait::Backoff {
        base: cfg.base,
        max: cfg.max,
        jitter,
    };
    let network = Wait::Backoff {
        base: cfg.network_base,
        max: cfg.network_max,
        jitter: true,
    };
    let at_once = |scope, wait| Effect {
        scope,
        threshold: 1,
        wait,
    };
    let account = |wait| Effect {
        scope: Account,
        threshold: cfg.account_threshold.max(1),
        wait,
    };
    let provider = |wait| Effect {
        scope: Provider,
        threshold: cfg.provider_threshold.max(1),
        wait,
    };
    match kind {
        FailureKind::RateLimited => vec![at_once(Model, backoff(false)), account(backoff(false))],
        FailureKind::UsageLimit => vec![at_once(Account, Wait::Long)],
        FailureKind::Auth => vec![at_once(Account, Wait::Owner)],
        FailureKind::Outage => vec![
            at_once(Model, backoff(true)),
            account(backoff(true)),
            provider(backoff(true)),
        ],
        FailureKind::Network => vec![at_once(Model, network), account(network), provider(network)],
        FailureKind::LocalServerDown => vec![at_once(Account, network)],
        FailureKind::ModelUnavailable => vec![at_once(Model, backoff(false))],
        FailureKind::ContextTooLong | FailureKind::InvalidRequest => vec![],
    }
}

/// The rest for an opening breaker. `opened` counts openings in a row (1 =
/// first), `unit` is a random number in `0..1` for jitter. A provider's
/// `retry_after` is respected, bounded only by `max_provider_wait`.
/// `None` means "until the owner acts".
pub fn open_for(
    wait: Wait,
    opened: u32,
    retry_after: Option<Duration>,
    unit: f64,
    cfg: &BreakerConfig,
) -> Option<Duration> {
    match (wait, retry_after) {
        (Wait::Owner, _) => None,
        (_, Some(asked)) => Some(asked.min(cfg.max_provider_wait)),
        (Wait::Long, None) => Some(cfg.usage_limit_wait),
        (Wait::Backoff { base, max, jitter }, None) => {
            let doublings = opened.saturating_sub(1).min(30);
            let plain = base.saturating_mul(2u32.saturating_pow(doublings)).min(max);
            Some(if jitter {
                plain.mul_f64(1.0 + cfg.jitter.clamp(0.0, 1.0) * unit.clamp(0.0, 1.0))
            } else {
                plain
            })
        }
    }
}

/// `now + wait`, saturating instead of overflowing.
pub fn add(now: DateTime<Utc>, wait: Duration) -> DateTime<Utc> {
    chrono::Duration::from_std(wait)
        .ok()
        .and_then(|d| now.checked_add_signed(d))
        .unwrap_or(DateTime::<Utc>::MAX_UTC)
}

/// The provider kind's stable snake_case name.
pub fn provider_name(p: ProviderKind) -> String {
    match serde_json::to_value(p) {
        Ok(serde_json::Value::String(s)) => s,
        // ProviderKind is a unit enum with snake_case names; this cannot happen.
        _ => format!("{p:?}").to_lowercase(),
    }
}

pub fn parse_provider(s: &str) -> Option<ProviderKind> {
    serde_json::from_value(serde_json::Value::String(s.to_string())).ok()
}

#[cfg(test)]
#[path = "breaker_tests.rs"]
mod tests;
