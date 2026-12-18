//! An employee's fallback chain: the JSON format the block editor edits
//! (documented in `CHAIN_FORMAT.md`, matching
//! `apps/desktop/src/features/fallback-blocks/types.ts`).
//!
//! A chain is a straight list of blocks. A `try` block runs a model; when it
//! fails with a condition listed in `on_failure` after `max_attempts` tries,
//! the work moves on to the next block. A `wait` block pauses before the next
//! block. The last block is an end block: `ask_owner` (pause and ask) or
//! `stop` (mark the work failed). Any problem not listed goes straight to the
//! end block. A chain never ends in "any model": that would be a downgrade.
//! Validation and the eligibility report live in [`crate::check`].

use crate::facts::ModelKey;
use aai_core::id::{AccountId, EmployeeId};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// Current version of the JSON format.
pub const CHAIN_FORMAT_VERSION: u32 = 1;
/// Most blocks in a chain, end block included (same as the editor).
pub const MAX_STEPS: usize = 20;
/// Most attempts of one `try` block (same as the editor).
pub const MAX_ATTEMPTS: u32 = 5;
/// Longest `wait` block: one hour (same as the editor).
pub const MAX_WAIT_SECONDS: u32 = 3_600;
pub const MAX_STEP_ID_LEN: usize = 64;

/// Which account a `try` block runs on.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum TryTarget {
    /// Any enabled, non-local account of this provider offering the model.
    Provider { provider: String, model_id: String },
    /// Exactly this account.
    Account {
        account_id: AccountId,
        model_id: String,
    },
    /// A model served on this computer, through its local account.
    Local {
        account_id: AccountId,
        model_id: String,
    },
}

impl TryTarget {
    pub fn model_id(&self) -> &str {
        match self {
            TryTarget::Provider { model_id, .. }
            | TryTarget::Account { model_id, .. }
            | TryTarget::Local { model_id, .. } => model_id,
        }
    }

    pub fn account_id(&self) -> Option<AccountId> {
        match self {
            TryTarget::Provider { .. } => None,
            TryTarget::Account { account_id, .. } | TryTarget::Local { account_id, .. } => {
                Some(*account_id)
            }
        }
    }
}

/// A problem that moves the work from a `try` block to the next block.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FailureCondition {
    RateLimited,
    OutOfCredits,
    UsageLimit,
    /// The key or sign-in is missing or rejected.
    SignIn,
    /// The provider's service is not answering (provider-wide breaker open).
    ProviderDown,
    ModelUnavailable,
    Network,
    ServerError,
    /// Every condition above.
    Any,
}

impl FailureCondition {
    pub const ALL: [FailureCondition; 9] = [
        FailureCondition::RateLimited,
        FailureCondition::OutOfCredits,
        FailureCondition::UsageLimit,
        FailureCondition::SignIn,
        FailureCondition::ProviderDown,
        FailureCondition::ModelUnavailable,
        FailureCondition::Network,
        FailureCondition::ServerError,
        FailureCondition::Any,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            FailureCondition::RateLimited => "rate_limited",
            FailureCondition::OutOfCredits => "out_of_credits",
            FailureCondition::UsageLimit => "usage_limit",
            FailureCondition::SignIn => "sign_in",
            FailureCondition::ProviderDown => "provider_down",
            FailureCondition::ModelUnavailable => "model_unavailable",
            FailureCondition::Network => "network",
            FailureCondition::ServerError => "server_error",
            FailureCondition::Any => "any",
        }
    }

    /// The conditions a failure kind counts as: a gateway kind
    /// (`aai_gateway::ProviderError::kind()`) or a router kind
    /// (`aai_router` `FailureKind`, snake_case, plus `provider_down` for an
    /// open provider-wide breaker). The router's `usage_limit` covers both
    /// spent credits and a used-up plan, so it counts as either. An unknown
    /// or invalid-request kind counts as none and goes to the end block,
    /// because another model would not fix it.
    pub fn for_failure_kind(kind: &str) -> &'static [FailureCondition] {
        use FailureCondition as C;
        match kind {
            "rate_limited" => &[C::RateLimited],
            "quota_exhausted" | "out_of_credits" => &[C::OutOfCredits],
            "usage_limit" => &[C::UsageLimit, C::OutOfCredits],
            "auth" | "missing_credential" | "credential_store" => &[C::SignIn],
            "provider_down" => &[C::ProviderDown],
            "outage" | "server" => &[C::ServerError],
            "model_not_found" | "unsupported" | "model_unavailable" | "context_too_long" => {
                &[C::ModelUnavailable]
            }
            "network" | "timeout" => &[C::Network],
            _ => &[],
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TryStep {
    /// Stable within the chain; generated by the editor.
    pub id: String,
    pub target: TryTarget,
    /// 1 to [`MAX_ATTEMPTS`].
    pub max_attempts: u32,
    pub on_failure: Vec<FailureCondition>,
}

impl TryStep {
    /// Whether `condition` moves the work on to the next block.
    pub fn moves_on(&self, condition: FailureCondition) -> bool {
        self.on_failure.contains(&FailureCondition::Any) || self.on_failure.contains(&condition)
    }

    /// Whether a failure of `kind` (see [`FailureCondition::for_failure_kind`])
    /// moves the work on. A kind with no condition never does, even with `any`.
    pub fn moves_on_kind(&self, kind: &str) -> bool {
        FailureCondition::for_failure_kind(kind)
            .iter()
            .any(|c| self.moves_on(*c))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WaitStep {
    pub id: String,
    /// 1 to [`MAX_WAIT_SECONDS`].
    pub seconds: u32,
}

/// One block. JSON: `{"type": "try" | "wait" | "ask_owner" | "stop", "id": ..., ...}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ChainStep {
    Try(TryStep),
    Wait(WaitStep),
    /// End: pause the work and ask the owner.
    AskOwner {
        id: String,
    },
    /// End: give up and mark the work failed.
    Stop {
        id: String,
    },
}

impl ChainStep {
    pub fn id(&self) -> &str {
        match self {
            ChainStep::Try(t) => &t.id,
            ChainStep::Wait(w) => &w.id,
            ChainStep::AskOwner { id } | ChainStep::Stop { id } => id,
        }
    }

    pub fn is_end(&self) -> bool {
        matches!(self, ChainStep::AskOwner { .. } | ChainStep::Stop { .. })
    }

    pub fn as_try(&self) -> Option<&TryStep> {
        match self {
            ChainStep::Try(t) => Some(t),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Chain {
    /// Format version, [`CHAIN_FORMAT_VERSION`].
    pub version: u32,
    pub employee_id: EmployeeId,
    pub steps: Vec<ChainStep>,
}

impl Chain {
    pub fn new(employee_id: EmployeeId, steps: Vec<ChainStep>) -> Self {
        Self {
            version: CHAIN_FORMAT_VERSION,
            employee_id,
            steps,
        }
    }

    pub fn tries(&self) -> impl Iterator<Item = &TryStep> {
        self.steps.iter().filter_map(ChainStep::as_try)
    }
}

/// One saved version of a chain.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredChain {
    pub chain: Chain,
    /// 1 for the first save; every save or undo adds one.
    pub version: i64,
    pub saved_by: String,
    pub session_id: String,
    pub note: String,
    /// Set when this version restores an earlier one.
    pub reverted_from: Option<i64>,
    pub saved_at: DateTime<Utc>,
}

/// What a `try` target resolves to once its account is known.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedTarget {
    pub key: ModelKey,
    pub local: bool,
}
