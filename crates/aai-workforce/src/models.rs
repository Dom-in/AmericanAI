//! `ModelClient` implemented over the router and gateway.
//!
//! Division of labour:
//! - the **router** ranks candidates (capabilities, cost, health, history) and
//!   explains why;
//! - this adapter applies the owner's explicit fallback order on top, sends
//!   each request through exactly one model, and retries transient errors;
//! - the **runtime** decides when to hand over and switch, so a handover
//!   report is always persisted before another model takes over.

use aai_core::id::AccountId;
use aai_gateway::{
    CallContext, ChatRequest, ChatResponse, FailureClass, Gateway, GatewayError, Message,
    ProviderError, ToolSpec,
};
use aai_router::{Capability, Complexity, ModelPreferences, Objective, Router, RoutingRequest};
use aai_runtime::{FailureKind, ModelClient, ModelFailure, ModelNeeds, ModelRef};
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};

/// One step of a user-defined fallback chain.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FallbackEntry {
    pub account_id: AccountId,
    /// A specific model on the account, or any model the account offers.
    #[serde(default)]
    pub model_id: Option<String>,
}

/// Model preferences for an agent, department or task type. Stored as JSON in
/// `ModelNeeds::policy`; every field is optional.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AgentModelPolicy {
    /// A saved routing policy (for example `local_only`, `cheapest_capable`).
    pub policy_id: Option<String>,
    pub objective: Option<Objective>,
    pub complexity: Option<Complexity>,
    pub preferences: ModelPreferences,
    /// The owner's fallback chain, most preferred first, e.g.
    /// Claude, then Gemini, then DeepSeek, then a local model.
    pub fallback_order: Vec<FallbackEntry>,
    /// Use only models named in `fallback_order`.
    pub only_listed: bool,
}

#[derive(Debug, Clone, Copy)]
pub struct RetryConfig {
    /// Extra attempts on the same model after a transient error.
    pub max_retries: u32,
    pub base_delay: Duration,
    pub max_delay: Duration,
    /// A provider's `retry-after` longer than this is not waited for; the
    /// runtime switches model instead.
    pub max_retry_after: Duration,
}

impl Default for RetryConfig {
    fn default() -> Self {
        Self {
            max_retries: 2,
            base_delay: Duration::from_millis(750),
            max_delay: Duration::from_secs(8),
            max_retry_after: Duration::from_secs(15),
        }
    }
}

/// Settings key for the owner's default fallback chain, used by every
/// employee whose own policy does not set one.
pub const DEFAULT_FALLBACK_ORDER_KEY: &str = "routing.fallback_order";

#[derive(Clone)]
pub struct RoutedModels {
    db: aai_storage::Db,
    router: Router,
    gateway: Gateway,
    stats: aai_router::StatsRepo,
    retry: RetryConfig,
}

impl RoutedModels {
    pub fn new(db: &aai_storage::Db, router: Router) -> Self {
        let gateway = router.gateway().clone();
        Self {
            db: db.clone(),
            router,
            gateway,
            stats: aai_router::StatsRepo::new(db.pool().clone()),
            retry: RetryConfig::default(),
        }
    }

    pub fn with_retry(mut self, retry: RetryConfig) -> Self {
        self.retry = retry;
        self
    }

    async fn policy(&self, needs: &ModelNeeds) -> Result<AgentModelPolicy, ModelFailure> {
        let mut policy: AgentModelPolicy = if needs.policy.is_null() {
            AgentModelPolicy::default()
        } else {
            serde_json::from_value(needs.policy.clone()).map_err(|e| {
                ModelFailure::new(
                    FailureKind::Fatal,
                    "invalid_policy",
                    format!("the agent's model policy is invalid: {e}"),
                )
            })?
        };
        if policy.fallback_order.is_empty() {
            policy.fallback_order = default_fallback_order(&self.db).await?;
        }
        Ok(policy)
    }

    /// The routing request for a run's needs under `policy` (also used by
    /// the application's employee-aware chooser).
    pub async fn routing_request(
        &self,
        needs: &ModelNeeds,
        policy: &AgentModelPolicy,
    ) -> Result<RoutingRequest, ModelFailure> {
        // The router derives requirements from the request shape. Context size
        // is deliberately not constrained here: the runtime fits the transcript
        // to whichever model is chosen.
        let mut chat = ChatRequest {
            messages: vec![Message::user("")],
            ..Default::default()
        };
        if needs.tools {
            chat.tools = vec![ToolSpec {
                name: "tool".into(),
                description: String::new(),
                input_schema: serde_json::json!({"type": "object"}),
            }];
        }
        let mut req = RoutingRequest::new(
            chat,
            needs.task_kind.clone().unwrap_or_else(|| "general".into()),
        )
        .with_preferences(ModelPreferences {
            named_accounts: policy.fallback_order.iter().map(|e| e.account_id).collect(),
            ..policy.preferences.clone()
        });
        if needs.vision {
            req = req.require(Capability::Vision);
        }
        if let Some(id) = &policy.policy_id {
            req = self.router.apply_policy(id, req).await.map_err(|e| {
                ModelFailure::new(FailureKind::Fatal, "invalid_policy", e.to_string())
            })?;
        }
        if let Some(o) = policy.objective {
            req = req.with_objective(o);
        }
        if let Some(c) = policy.complexity {
            req = req.with_complexity(c);
        }
        Ok(req)
    }
}

/// The owner's default fallback chain (empty when none is set).
pub async fn default_fallback_order(
    db: &aai_storage::Db,
) -> Result<Vec<FallbackEntry>, ModelFailure> {
    db.settings()
        .get::<Vec<FallbackEntry>>(DEFAULT_FALLBACK_ORDER_KEY)
        .await
        .map(Option::unwrap_or_default)
        .map_err(|e| {
            ModelFailure::new(
                FailureKind::Fatal,
                "invalid_policy",
                format!("the default fallback order could not be read: {e}"),
            )
        })
}

/// Save the owner's default fallback chain. An empty list removes it.
pub async fn set_default_fallback_order(
    db: &aai_storage::Db,
    order: &[FallbackEntry],
) -> Result<(), aai_storage::StorageError> {
    db.settings().set(DEFAULT_FALLBACK_ORDER_KEY, &order).await
}

fn position(order: &[FallbackEntry], account: AccountId, model: &str) -> Option<usize> {
    order
        .iter()
        .position(|e| e.account_id == account && e.model_id.as_deref().is_none_or(|m| m == model))
}

#[async_trait]
impl ModelClient for RoutedModels {
    async fn select(
        &self,
        needs: &ModelNeeds,
        _estimated_tokens: u32,
        exclude: &[ModelRef],
    ) -> Result<ModelRef, ModelFailure> {
        let policy = self.policy(needs).await?;
        let req = self.routing_request(needs, &policy).await?;
        let explanation = self
            .router
            .explain(&req)
            .await
            .map_err(|e| ModelFailure::new(FailureKind::NoRoute, "no_route", e.to_string()))?;

        let mut candidates: Vec<_> = explanation
            .candidates
            .iter()
            .filter(|c| {
                !exclude
                    .iter()
                    .any(|x| x.account_id == c.account_id && x.model_id == c.model_id)
            })
            .filter(|c| {
                !policy.only_listed
                    || position(&policy.fallback_order, c.account_id, &c.model_id).is_some()
            })
            .collect();
        // The owner's explicit order outranks the router's score. Sorting is
        // stable, so unlisted models keep the router's ranking after the listed ones.
        candidates.sort_by_key(|c| {
            position(&policy.fallback_order, c.account_id, &c.model_id).unwrap_or(usize::MAX)
        });

        match candidates.first() {
            Some(c) => Ok(ModelRef {
                account_id: c.account_id,
                model_id: c.model_id.clone(),
                provider: format!("{} ({})", c.provider.descriptor().name, c.account_name),
                context_window: c.context_window,
            }),
            None => {
                let why = if explanation.candidates.is_empty() {
                    explanation.summary
                } else {
                    format!(
                        "every suitable model has already failed for this task ({} tried)",
                        exclude.len()
                    )
                };
                Err(ModelFailure::new(FailureKind::NoRoute, "no_route", why))
            }
        }
    }

    async fn call(
        &self,
        model: &ModelRef,
        req: &ChatRequest,
        ctx: &CallContext,
    ) -> Result<ChatResponse, ModelFailure> {
        let mut req = req.clone();
        req.model = model.model_id.clone();
        let rref = aai_router::ModelRef::new(model.account_id, model.model_id.clone());
        let task_kind = ctx.purpose.clone().unwrap_or_else(|| "general".into());
        let mut attempt = 0u32;
        loop {
            let started = Instant::now();
            let result = self.gateway.chat(model.account_id, &req, ctx).await;
            let latency_ms = started.elapsed().as_millis() as u64;
            let error = match result {
                Ok(resp) => {
                    let outcome = aai_router::RequestOutcome {
                        success: true,
                        latency_ms,
                        input_tokens: resp.usage.input_tokens,
                        output_tokens: resp.usage.output_tokens,
                        cost_usd: None,
                    };
                    if let Err(e) = self.stats.record_request(&rref, &task_kind, &outcome).await {
                        tracing::error!(error = %e, "failed to record model statistics");
                    }
                    return Ok(resp);
                }
                Err(GatewayError::Provider(e)) => e,
                Err(GatewayError::AccountNotFound(_)) => {
                    return Err(ModelFailure::new(
                        FailureKind::AccountUnavailable,
                        "account_missing",
                        "this account is no longer connected",
                    ));
                }
                Err(other) => {
                    return Err(ModelFailure::new(
                        FailureKind::AccountUnavailable,
                        "gateway",
                        other.to_string(),
                    ));
                }
            };

            let class = error.class();
            if matches!(
                class,
                FailureClass::Transient | FailureClass::ModelIncompatible
            ) {
                let outcome = aai_router::RequestOutcome {
                    success: false,
                    latency_ms,
                    input_tokens: None,
                    output_tokens: None,
                    cost_usd: None,
                };
                if let Err(e) = self.stats.record_request(&rref, &task_kind, &outcome).await {
                    tracing::error!(error = %e, "failed to record model statistics");
                }
            }
            let kind = match class {
                FailureClass::Transient => FailureKind::Transient,
                FailureClass::AccountUnavailable => FailureKind::AccountUnavailable,
                FailureClass::ModelIncompatible => FailureKind::ModelIncompatible,
                FailureClass::Fatal => FailureKind::Fatal,
            };
            // A provider's retry-after travels with the failure, so the run can wait exactly that long.
            let failure = ModelFailure::new(kind, error.kind(), error.to_string())
                .with_retry_after(error.retry_after());
            if class != FailureClass::Transient || attempt >= self.retry.max_retries {
                return Err(failure);
            }
            // A temporary problem: wait and try the same model again rather than
            // switching. A long provider-requested wait is not worth holding the
            // agent for; let the runtime move the work instead.
            let delay = match error {
                ProviderError::RateLimited {
                    retry_after: Some(d),
                } if d > self.retry.max_retry_after => return Err(failure),
                ProviderError::RateLimited {
                    retry_after: Some(d),
                } => d,
                _ => {
                    (self.retry.base_delay * 2u32.saturating_pow(attempt)).min(self.retry.max_delay)
                }
            };
            attempt += 1;
            if !delay.is_zero() {
                tokio::time::sleep(delay).await;
            }
        }
    }
}
