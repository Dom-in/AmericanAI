//! What a caller asks the router for: a provider-neutral chat request plus the
//! intent that decides where it should run.

use aai_core::id::AccountId;
use aai_gateway::{CallContext, Capabilities, ChatRequest, ProviderKind, Support};
use serde::{Deserialize, Serialize};

/// Output tokens reserved when the request does not set `max_tokens`, so a
/// model whose window the prompt exactly fills is not chosen.
pub const DEFAULT_RESERVED_OUTPUT_TOKENS: u32 = 1024;

/// Task kind used when the caller gives none.
pub const DEFAULT_TASK_KIND: &str = "general";

/// One model on one connected account: the unit the router chooses between.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ModelRef {
    pub account_id: AccountId,
    pub model_id: String,
}

impl ModelRef {
    pub fn new(account_id: AccountId, model_id: impl Into<String>) -> Self {
        Self {
            account_id,
            model_id: model_id.into(),
        }
    }
}

/// How demanding the work is. Compared against the user-assigned model tier
/// (`ModelOverrides::tier`, 1 to 5); the router never infers a tier from a model name.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum Complexity {
    Trivial,
    Simple,
    #[default]
    Moderate,
    Complex,
    Frontier,
}

impl Complexity {
    /// The model tier (1 to 5) that matches this complexity.
    pub fn target_tier(self) -> u8 {
        match self {
            Self::Trivial => 1,
            Self::Simple => 2,
            Self::Moderate => 3,
            Self::Complex => 4,
            Self::Frontier => 5,
        }
    }
}

/// What to optimise for when several models can do the job.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Objective {
    /// Lowest known cost among capable models.
    Cheapest,
    /// Trade quality, cost, speed and reliability evenly.
    #[default]
    Balanced,
    /// Strongest and most reliable model; cost is ignored.
    Best,
    /// Lowest measured latency.
    Fastest,
}

/// A model capability that can be a hard requirement.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Capability {
    Tools,
    Vision,
    StructuredOutput,
    Streaming,
    Reasoning,
    AudioInput,
    Embeddings,
}

impl Capability {
    /// Human-readable name used in explanations ("no vision support").
    pub fn label(self) -> &'static str {
        match self {
            Self::Tools => "tool calling",
            Self::Vision => "vision",
            Self::StructuredOutput => "structured output",
            Self::Streaming => "streaming",
            Self::Reasoning => "reasoning",
            Self::AudioInput => "audio input",
            Self::Embeddings => "embeddings",
        }
    }

    /// What a model's capability record says about this capability.
    pub fn support_in(self, caps: &Capabilities) -> Support {
        match self {
            Self::Tools => caps.tools,
            Self::Vision => caps.vision,
            Self::StructuredOutput => caps.structured_output,
            Self::Streaming => caps.streaming,
            Self::Reasoning => caps.reasoning,
            Self::AudioInput => caps.audio_input,
            Self::Embeddings => caps.embeddings,
        }
    }
}

/// Hard requirements a model must meet to be considered at all.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Requirements {
    /// Sorted, without duplicates.
    pub capabilities: Vec<Capability>,
    /// Context window needed: estimated prompt tokens plus reserved output.
    pub min_context_tokens: u32,
    /// Estimated prompt tokens (a rough chars/4 estimate, never a measurement).
    pub estimated_input_tokens: u32,
    /// Output tokens reserved on top of the prompt.
    pub reserved_output_tokens: u32,
}

/// The user's constraints and wishes about which models may be used.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ModelPreferences {
    /// Try this account first (combined with `pinned_model` when both are set).
    pub pinned_account: Option<AccountId>,
    /// Try this model id first. Other candidates remain as fallbacks.
    pub pinned_model: Option<String>,
    /// Model ids to favour, most preferred first. A boost, not a requirement.
    pub preferred_models: Vec<String>,
    pub excluded_providers: Vec<ProviderKind>,
    pub excluded_accounts: Vec<AccountId>,
    pub excluded_models: Vec<String>,
    /// Accounts the owner's fallback chain names. Only these may stand in for
    /// one another across an OpenAI API key and a ChatGPT plan.
    pub named_accounts: Vec<AccountId>,
    /// Only models running on the user's own hardware.
    pub local_only: bool,
    /// Only accounts in this group (e.g. "work").
    pub account_group: Option<String>,
    /// Exclude models whose estimated cost for this request exceeds the cap.
    /// Applies only when pricing is known; see `require_known_pricing`.
    pub max_cost_per_request_usd: Option<f64>,
    /// Also exclude models whose pricing is unknown.
    pub require_known_pricing: bool,
    /// Exclude models the user has rated above this tier (1 to 5).
    pub max_tier: Option<u8>,
}

impl ModelPreferences {
    /// Combine two sets of preferences so that every restriction of either
    /// side holds. `self` is the base (for example a company policy) and
    /// `over` the more specific layer (an employee or a single request), whose
    /// pin wins when both pin something. Preferred models of `over` come first.
    pub fn merged_with(&self, over: &ModelPreferences) -> ModelPreferences {
        fn union<T: Clone + PartialEq>(first: &[T], second: &[T]) -> Vec<T> {
            let mut out: Vec<T> = Vec::with_capacity(first.len() + second.len());
            for item in first.iter().chain(second) {
                if !out.contains(item) {
                    out.push(item.clone());
                }
            }
            out
        }
        fn tighter<T: PartialOrd + Copy>(a: Option<T>, b: Option<T>) -> Option<T> {
            match (a, b) {
                (Some(x), Some(y)) => Some(if y < x { y } else { x }),
                (x, None) => x,
                (None, y) => y,
            }
        }
        let over_pins = over.pinned_account.is_some() || over.pinned_model.is_some();
        ModelPreferences {
            pinned_account: if over_pins {
                over.pinned_account
            } else {
                self.pinned_account
            },
            pinned_model: if over_pins {
                over.pinned_model.clone()
            } else {
                self.pinned_model.clone()
            },
            preferred_models: union(&over.preferred_models, &self.preferred_models),
            excluded_providers: union(&self.excluded_providers, &over.excluded_providers),
            excluded_accounts: union(&self.excluded_accounts, &over.excluded_accounts),
            excluded_models: union(&self.excluded_models, &over.excluded_models),
            named_accounts: union(&self.named_accounts, &over.named_accounts),
            local_only: self.local_only || over.local_only,
            account_group: over
                .account_group
                .clone()
                .or_else(|| self.account_group.clone()),
            max_cost_per_request_usd: tighter(
                self.max_cost_per_request_usd,
                over.max_cost_per_request_usd,
            ),
            require_known_pricing: self.require_known_pricing || over.require_known_pricing,
            max_tier: tighter(self.max_tier, over.max_tier),
        }
    }
}

/// A chat request plus everything the router needs to place it.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RoutingRequest {
    /// The conversation. `chat.model` is ignored: the router fills it in per attempt.
    pub chat: ChatRequest,
    /// Free label for the kind of work ("rust_development", "research",
    /// "classification"). Performance statistics are kept per task kind.
    #[serde(default)]
    pub task_kind: String,
    #[serde(default)]
    pub complexity: Complexity,
    #[serde(default)]
    pub objective: Objective,
    /// Capabilities required in addition to those derived from the request.
    #[serde(default)]
    pub extra_capabilities: Vec<Capability>,
    /// Require at least this context window even if the request looks smaller.
    #[serde(default)]
    pub min_context_tokens: Option<u32>,
    /// Output tokens to reserve when `chat.max_tokens` is not set.
    #[serde(default)]
    pub reserved_output_tokens: Option<u32>,
    /// When `false`, a model whose context window is too small is excluded
    /// instead of being offered a trimmed conversation (see [`crate::context`]).
    #[serde(default = "default_true")]
    pub allow_context_fitting: bool,
    #[serde(default)]
    pub preferences: ModelPreferences,
    /// Who is asking; passed to the gateway for usage attribution.
    #[serde(default)]
    pub ctx: CallContext,
}

fn default_true() -> bool {
    true
}

impl RoutingRequest {
    /// A request with balanced defaults for the given kind of work.
    pub fn new(chat: ChatRequest, task_kind: impl Into<String>) -> Self {
        Self {
            chat,
            task_kind: task_kind.into(),
            allow_context_fitting: true,
            ..Default::default()
        }
    }

    pub fn with_complexity(mut self, complexity: Complexity) -> Self {
        self.complexity = complexity;
        self
    }

    pub fn with_objective(mut self, objective: Objective) -> Self {
        self.objective = objective;
        self
    }

    pub fn with_preferences(mut self, preferences: ModelPreferences) -> Self {
        self.preferences = preferences;
        self
    }

    pub fn with_context(mut self, ctx: CallContext) -> Self {
        self.ctx = ctx;
        self
    }

    pub fn require(mut self, capability: Capability) -> Self {
        if !self.extra_capabilities.contains(&capability) {
            self.extra_capabilities.push(capability);
        }
        self
    }

    /// The task kind as used for statistics: trimmed, lower-cased, never empty.
    pub fn normalized_task_kind(&self) -> String {
        normalize_task_kind(&self.task_kind)
    }

    /// Output tokens kept free on top of the prompt.
    pub fn reserved_output(&self) -> u32 {
        self.chat
            .max_tokens
            .or(self.reserved_output_tokens)
            .unwrap_or(DEFAULT_RESERVED_OUTPUT_TOKENS)
    }

    /// Hard requirements: derived from the request itself (tools present,
    /// images present, JSON schema set, prompt size) plus the explicit extras.
    /// `streaming` adds the streaming capability for `Router::chat_stream`.
    pub fn requirements(&self, streaming: bool) -> Requirements {
        let mut capabilities = self.extra_capabilities.clone();
        if self.chat.needs_tools() {
            capabilities.push(Capability::Tools);
        }
        if self.chat.needs_vision() {
            capabilities.push(Capability::Vision);
        }
        if self.chat.json_schema.is_some() {
            capabilities.push(Capability::StructuredOutput);
        }
        if streaming {
            capabilities.push(Capability::Streaming);
        }
        capabilities.sort();
        capabilities.dedup();
        let estimated_input_tokens = self.chat.estimate_tokens();
        let reserved_output_tokens = self.reserved_output();
        let derived = estimated_input_tokens.saturating_add(reserved_output_tokens);
        Requirements {
            capabilities,
            min_context_tokens: derived.max(self.min_context_tokens.unwrap_or(0)),
            estimated_input_tokens,
            reserved_output_tokens,
        }
    }
}

/// Normalise a task-kind label so "Rust_Development " and "rust_development"
/// share statistics. Empty labels become [`DEFAULT_TASK_KIND`].
pub fn normalize_task_kind(kind: &str) -> String {
    let k = kind.trim().to_lowercase();
    if k.is_empty() {
        DEFAULT_TASK_KIND.to_string()
    } else {
        k
    }
}

#[cfg(test)]
#[path = "request_tests.rs"]
mod tests;
