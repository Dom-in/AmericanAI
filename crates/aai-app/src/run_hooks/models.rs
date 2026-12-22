//! [`FallbackModels`]: the employee runtime's `ModelClient` with the router's
//! universal fallback wired in (aai-router FALLBACK_WIRING.md). The budget
//! gate (`aai_workforce::BudgetedModels`) wraps it.
//!
//! - `select` asks `Router::choose_for_employee` with the employee's chain
//!   (its own fallback order, else the router's default chain, else the
//!   workforce's saved default order). Runs without an employee stamp
//!   (started before this wiring) use the plain [`RoutedModels`] ranking.
//! - `call` sends through exactly that model and reports every outcome to
//!   the router's breakers; a success on the preferred option ends the
//!   employee's fallback (switch-back). Retrying the same model or moving on
//!   follows the chain step's rules (`fallback::after_failure`).
//!
//! Switching never loses work: the engine persists a handover report and
//! keeps the transcript and tool records of the run whatever model serves
//! the next turn; this client only decides which model that is.

use super::{policy_automation, policy_employee};
use crate::automations::{AutomationModels, Turn};
use aai_core::id::{AccountId, EmployeeId};
use aai_gateway::{
    CallContext, ChatRequest, ChatResponse, FailureClass, Gateway, GatewayError, ProviderError,
};
use aai_router::fallback::{
    ChainEntry, ChainTarget, Choice, FailureReport, FallbackChain, StepAction, StepDefaults,
    StepRules, after_failure,
};
use aai_router::{RequestOutcome, Router, RouterError, StatsRepo};
use aai_runtime::{FailureKind, ModelClient, ModelFailure, ModelNeeds, ModelRef};
use aai_workforce::{AgentModelPolicy, FallbackEntry, RoutedModels, default_fallback_order};
use async_trait::async_trait;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Instant;

type Key = (AccountId, String);

#[derive(Clone)]
pub struct FallbackModels {
    inner: RoutedModels,
    router: Router,
    gateway: Gateway,
    db: aai_storage::Db,
    stats: StatsRepo,
    defaults: StepDefaults,
    /// Rules of the chain step each chosen model serves.
    rules: Arc<Mutex<HashMap<Key, StepRules>>>,
    /// Employees whose step rules said "do not move on": their next choice
    /// waits instead of taking the next option.
    held: Arc<Mutex<HashMap<EmployeeId, String>>>,
    /// Models the owner chose for single automations.
    automations: Option<AutomationModels>,
}

fn invalid_policy(e: impl std::fmt::Display) -> ModelFailure {
    ModelFailure::new(FailureKind::Fatal, "invalid_policy", e.to_string())
}

/// The workforce's fallback order as a router chain: each entry names an
/// account and optionally a model; the router fills in the provider.
pub fn to_chain(order: &[FallbackEntry], only_listed: bool) -> FallbackChain {
    let mut chain = FallbackChain::new(
        order
            .iter()
            .map(|e| ChainEntry {
                target: ChainTarget {
                    model_id: e.model_id.clone(),
                    provider: None,
                    account_id: Some(e.account_id),
                },
                rules: StepRules::default(),
            })
            .collect(),
    );
    chain.only_listed = only_listed;
    chain
}

fn class_kind(class: FailureClass) -> FailureKind {
    match class {
        FailureClass::Transient => FailureKind::Transient,
        FailureClass::AccountUnavailable => FailureKind::AccountUnavailable,
        FailureClass::ModelIncompatible => FailureKind::ModelIncompatible,
        FailureClass::Fatal => FailureKind::Fatal,
    }
}

impl FallbackModels {
    pub fn new(db: &aai_storage::Db, router: Router) -> Self {
        Self {
            inner: RoutedModels::new(db, router.clone()),
            gateway: router.gateway().clone(),
            stats: StatsRepo::new(db.pool().clone()),
            router,
            db: db.clone(),
            defaults: StepDefaults::default(),
            rules: Arc::default(),
            held: Arc::default(),
            automations: None,
        }
    }

    /// Use the model an automation was given for the tasks it creates.
    pub fn with_automation_models(mut self, models: AutomationModels) -> Self {
        self.automations = Some(models);
        self
    }

    /// Replace the per-step defaults (tests use short back-offs).
    pub fn with_step_defaults(mut self, defaults: StepDefaults) -> Self {
        self.defaults = defaults;
        self
    }

    /// The employee's chain: its own order, else the router's default chain,
    /// else the workforce's saved default order.
    async fn chain(&self, policy: &AgentModelPolicy) -> Result<FallbackChain, ModelFailure> {
        if !policy.fallback_order.is_empty() {
            return Ok(to_chain(&policy.fallback_order, policy.only_listed));
        }
        let mut chain = self
            .router
            .default_fallback_chain()
            .await
            .map_err(invalid_policy)?;
        if chain.entries.is_empty() {
            chain = to_chain(&default_fallback_order(&self.db).await?, false);
        }
        chain.only_listed |= policy.only_listed;
        Ok(chain)
    }

    /// The chosen option as the engine wants it; its step's rules are kept
    /// for the calls that follow.
    fn take(&self, choice: Choice) -> ModelRef {
        let c = choice.candidate;
        Self::lock(&self.rules).insert((c.account_id, c.model_id.clone()), choice.rules);
        ModelRef {
            account_id: c.account_id,
            provider: format!("{} ({})", c.provider.descriptor().name, c.account_name),
            context_window: c.context_window,
            model_id: c.model_id,
        }
    }

    fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
        m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Send through exactly `model`, retrying it or giving up as the step's
    /// rules say, and report each outcome to the router.
    async fn send(
        &self,
        employee: EmployeeId,
        model: &ModelRef,
        req: &ChatRequest,
        ctx: &CallContext,
    ) -> Result<ChatResponse, ModelFailure> {
        let mut req = req.clone();
        req.model = model.model_id.clone();
        let rref = aai_router::ModelRef::new(model.account_id, model.model_id.clone());
        let key = (model.account_id, model.model_id.clone());
        let rules = Self::lock(&self.rules)
            .get(&key)
            .cloned()
            .unwrap_or_default();
        let task_kind = ctx.purpose.clone().unwrap_or_else(|| "general".into());
        let mut attempts = 0u32;
        loop {
            attempts += 1;
            let started = Instant::now();
            let result = self.gateway.chat(model.account_id, &req, ctx).await;
            let latency_ms = started.elapsed().as_millis() as u64;
            let error: ProviderError = match result {
                Ok(resp) => {
                    self.record_stats(&rref, &task_kind, true, latency_ms, Some(&resp))
                        .await;
                    if let Err(e) = self.router.record_success(Some(employee), &rref).await {
                        tracing::error!(error = %e, "could not report a model success to the router");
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
            if error.is_tool_call_unreadable() {
                // The model's own answer: nothing is wrong with the model or
                // the account, so no breaker opens. Asked again, it may write
                // the call right; after that the work waits with this reason.
                self.record_stats(&rref, &task_kind, false, latency_ms, None)
                    .await;
                let failure = ModelFailure::new(
                    FailureKind::ModelIncompatible,
                    error.code(),
                    error.to_string(),
                );
                if attempts >= self.defaults.max_attempts.max(1) {
                    return Err(failure);
                }
                let wait = self
                    .defaults
                    .backoff
                    .saturating_mul(attempts)
                    .min(self.defaults.max_wait);
                tracing::warn!(model = %model.model_id, attempts, error = %error, "the model wrote a tool call that could not be read; asking again");
                tokio::time::sleep(wait).await;
                continue;
            }
            let report = FailureReport::from(&error);
            if let Err(e) = self.router.record_failure(&rref, &report).await {
                tracing::error!(error = %e, "could not report a model failure to the router");
            }
            let class = error.class();
            if matches!(
                class,
                FailureClass::Transient | FailureClass::ModelIncompatible
            ) {
                self.record_stats(&rref, &task_kind, false, latency_ms, None)
                    .await;
            }
            let failure = ModelFailure::new(class_kind(class), error.code(), error.to_string())
                .with_retry_after(error.retry_after());
            match after_failure(&rules, &report, attempts, &self.defaults) {
                StepAction::RetrySame { after_ms } => {
                    if after_ms > 0 {
                        tokio::time::sleep(std::time::Duration::from_millis(after_ms)).await;
                    }
                }
                StepAction::NextOption => return Err(failure),
                StepAction::Stop { reason } => {
                    if class != FailureClass::Fatal {
                        Self::lock(&self.held).insert(employee, reason);
                    }
                    return Err(failure);
                }
            }
        }
    }

    async fn record_stats(
        &self,
        rref: &aai_router::ModelRef,
        task_kind: &str,
        success: bool,
        latency_ms: u64,
        resp: Option<&ChatResponse>,
    ) {
        let outcome = RequestOutcome {
            success,
            latency_ms,
            input_tokens: resp.and_then(|r| r.usage.input_tokens),
            output_tokens: resp.and_then(|r| r.usage.output_tokens),
            cost_usd: None,
        };
        if let Err(e) = self.stats.record_request(rref, task_kind, &outcome).await {
            tracing::error!(error = %e, "failed to record model statistics");
        }
    }
}

#[async_trait]
impl ModelClient for FallbackModels {
    async fn select(
        &self,
        needs: &ModelNeeds,
        estimated_tokens: u32,
        exclude: &[ModelRef],
    ) -> Result<ModelRef, ModelFailure> {
        let Some(employee) = policy_employee(&needs.policy) else {
            return self.inner.select(needs, estimated_tokens, exclude).await;
        };
        if let Some(reason) = Self::lock(&self.held).remove(&employee) {
            return Err(ModelFailure::new(
                FailureKind::NoRoute,
                "step_rules_stop",
                reason,
            ));
        }
        let policy: AgentModelPolicy = serde_json::from_value(needs.policy.clone())
            .map_err(|e| invalid_policy(format!("the agent's model policy is invalid: {e}")))?;
        let req = self.inner.routing_request(needs, &policy).await?;
        let chain = self.chain(&policy).await?;
        let excluded: Vec<_> = exclude
            .iter()
            .map(|m| aai_router::ModelRef::new(m.account_id, m.model_id.clone()))
            .collect();
        if let Some(automations) = &self.automations
            && let Some(workflow) = policy_automation(&needs.policy)
        {
            // Read now, not when the run began: changing the choice also
            // frees work that waits for a model.
            let chosen = automations.get(workflow).await.map_err(invalid_policy)?;
            if let Some(chosen) = chosen {
                let turn = Turn {
                    employee,
                    chain: &chain,
                    request: &req,
                    exclude: &excluded,
                };
                let choice = automations
                    .choose(&self.router, workflow, &chosen, turn)
                    .await
                    .map_err(|why| ModelFailure::new(FailureKind::NoRoute, "no_route", why))?;
                return Ok(self.take(choice));
            }
        }
        let decision = match self
            .router
            .choose_for_employee(employee, &chain, &req, &excluded)
            .await
        {
            Ok(d) => d,
            // Usable options exist but none is allowed for this employee:
            // wait for the owner, never a weaker substitute.
            Err(RouterError::NoEligibleOption(e)) => {
                return Err(ModelFailure::new(
                    FailureKind::NoRoute,
                    "no_eligible_option",
                    e.to_string(),
                ));
            }
            Err(e) => {
                return Err(ModelFailure::new(
                    FailureKind::NoRoute,
                    "no_route",
                    e.to_string(),
                ));
            }
        };
        Ok(self.take(decision.choice))
    }

    async fn call(
        &self,
        model: &ModelRef,
        req: &ChatRequest,
        ctx: &CallContext,
    ) -> Result<ChatResponse, ModelFailure> {
        let Some(employee) = ctx.employee_id else {
            // Not an employee's call: no chain or fallback state to keep.
            return self.inner.call(model, req, ctx).await;
        };
        self.send(employee, model, req, ctx).await
    }
}
