//! The router service: pick a model, send the request, and keep going when
//! the first choice fails.
//!
//! # How a request is executed
//!
//! 1. Take a [`Snapshot`] of accounts, models, statistics and month-to-date spend.
//! 2. Rank candidates with [`select_candidates`] (pure).
//! 3. Walk the ranking. What happens after a failure depends on its
//!    [`FailureClass`]:
//!    * **Transient** (rate limit, 5xx, network, timeout): retry the same
//!      candidate with exponential backoff and jitter, honouring a short
//!      `retry_after`. When retries run out, or the provider asks for a long
//!      wait, move on.
//!    * **AccountUnavailable** (quota, credentials): skip every remaining
//!      candidate on that account.
//!    * **ModelIncompatible**: skip that model. If the complaint is the
//!      context length, first retry once with a trimmed conversation.
//!    * **Fatal** (the request itself is invalid): stop immediately. Another
//!      model would reject it too.
//! 4. When a candidate is given up for availability reasons (transient
//!    failures that outlasted their retries, credentials, quota), it is rested
//!    in a router cooldown (see [`crate::fallback`]) and the remaining
//!    candidates serving the *same model on another account of the same
//!    provider* move to the front: accounts rotate before the model changes.
//! 5. A global attempt cap and an overall deadline bound the whole loop.
//!
//! The same provider-neutral `ChatRequest` is sent to each candidate, so a
//! fallback carries the entire conversation with it. The gateway persists
//! account cooldowns and the router persists model cooldowns, so a candidate
//! that just failed is filtered out of later requests until both expire.
//!
//! # Streaming
//!
//! [`Router::chat_stream`] can only fall back *before the first event is
//! yielded*: the router opens the stream and waits for its first event; if
//! opening fails or the first event is an error, the next candidate is tried.
//! Once an event has been handed to the caller the response is committed to
//! that model, and any later error is delivered in-stream, unchanged.

use crate::clock::{Clock, Sleeper, SystemClock, TokioSleeper};
use crate::context::{FittedRequest, fit_request};
use crate::error::{ExhaustedReason, RouterError};
use crate::fallback::{
    AllowAll, BreakerConfig, BreakerStore, CandidateFilter, CostCatalog, FailureKind,
    FailureReport, StateStore, prefer_same_model,
};
use crate::policy::PolicyStore;
use crate::request::{ModelRef, Requirements, RoutingRequest};
use crate::selection::{Candidate, Exclusion, NoRoute, Selection, SelectionConfig, Snapshot};
use crate::stats::{ModelStats, RequestOutcome, StatsRepo};
use aai_core::id::AccountId;
use aai_core::{Event, EventBus, EventKind};
use aai_gateway::{
    CallContext, ChatRequest, ChatResponse, EventStream, FailureClass, Gateway, GatewayError,
    ProviderError, StreamEvent, Usage, UsageGroup,
};
use aai_storage::Db;
use chrono::{DateTime, Datelike, NaiveDate, Utc};
use futures::StreamExt;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::{HashMap, HashSet};
use std::hash::{BuildHasher, Hasher};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Limits and tunables for execution.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RouterConfig {
    /// Hard cap on provider calls for one routed request, across all
    /// candidates and retries.
    pub max_attempts: u32,
    /// Retries of the *same* candidate after a transient failure.
    pub max_retries_per_candidate: u32,
    /// First backoff; doubles on each retry of the same candidate.
    pub base_backoff: Duration,
    pub max_backoff: Duration,
    /// Random extra wait as a fraction of the backoff (0.2 = up to +20%).
    /// Set to 0 for a deterministic schedule.
    pub jitter: f64,
    /// A provider-requested `retry_after` up to this long is waited out on the
    /// same candidate; anything longer moves on to the next candidate at once.
    pub max_retry_after: Duration,
    /// Overall time budget for one routed request. Checked before every
    /// attempt and before every wait; a call already in flight is not cut off.
    pub deadline: Duration,
    /// When a provider reports the context as too long, the conversation is
    /// trimmed to this fraction of its estimated size (or the model's known
    /// window, whichever is smaller) and retried once.
    pub context_shrink_factor: f64,
    pub selection: SelectionConfig,
    /// Circuit breakers per model, account and provider (see [`crate::fallback`]).
    #[serde(default)]
    pub breaker: BreakerConfig,
}

impl Default for RouterConfig {
    fn default() -> Self {
        Self {
            max_attempts: 8,
            max_retries_per_candidate: 2,
            base_backoff: Duration::from_millis(500),
            max_backoff: Duration::from_secs(8),
            jitter: 0.2,
            max_retry_after: Duration::from_secs(10),
            deadline: Duration::from_secs(120),
            context_shrink_factor: 0.75,
            selection: SelectionConfig::default(),
            breaker: BreakerConfig::default(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AttemptOutcome {
    Success,
    /// The provider call was made and failed.
    Failed,
    /// No call was made (the conversation could not be fitted to the model).
    Skipped,
}

/// One step of the fallback chain, in the order it happened.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Attempt {
    pub account_id: AccountId,
    pub model_id: String,
    pub outcome: AttemptOutcome,
    /// Stable identifier of the failure (`ProviderError::kind`, or
    /// `"gateway"` / `"context_cannot_fit"`). `None` on success.
    pub error_kind: Option<String>,
    pub error_message: Option<String>,
    /// Wall time of the call. For a stream: time until its first event.
    pub latency_ms: u64,
    /// Messages trimmed from the conversation for this attempt (0 = sent in full).
    pub omitted_messages: usize,
    /// How long the provider asked callers to wait before retrying (a rate
    /// limit's `retry-after`), in milliseconds. `None` when it did not say.
    #[serde(default)]
    pub retry_after_ms: Option<u64>,
}

impl Attempt {
    /// The provider-requested wait before retrying, if any.
    pub fn retry_after(&self) -> Option<Duration> {
        self.retry_after_ms.map(Duration::from_millis)
    }
}

/// A completed chat plus how it was routed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RoutedResponse {
    pub response: ChatResponse,
    /// The account and model that produced `response`.
    pub account_id: AccountId,
    pub model_id: String,
    /// Every attempt including the successful last one.
    pub attempts: Vec<Attempt>,
    /// Messages omitted by context fitting in the request that succeeded.
    pub omitted_messages: usize,
}

/// A started stream plus how it was routed. See the module docs: no fallback
/// happens after this value is returned.
pub struct RoutedStream {
    pub account_id: AccountId,
    pub model_id: String,
    /// Every attempt up to and including the one that started streaming.
    pub attempts: Vec<Attempt>,
    pub omitted_messages: usize,
    /// Events from the chosen model; ends with `StreamEvent::Completed` on success.
    pub stream: EventStream,
}

/// The routing decision for a request, without sending anything.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RoutingExplanation {
    pub task_kind: String,
    pub requirements: Requirements,
    /// Ranked best first, each with its score breakdown and reasons.
    pub candidates: Vec<Candidate>,
    pub exclusions: Vec<Exclusion>,
    /// The model that would be tried first.
    pub chosen: Option<ModelRef>,
    /// One sentence for the UI.
    pub summary: String,
}

/// The Intelligent Model Router. Cheap to clone.
#[derive(Clone)]
pub struct Router {
    gateway: Gateway,
    stats: StatsRepo,
    policies: PolicyStore,
    pub(crate) breakers: BreakerStore,
    pub(crate) states: StateStore,
    pub(crate) settings: aai_storage::Settings,
    pub(crate) filter: Arc<dyn CandidateFilter>,
    pub(crate) cost_catalog: Option<Arc<dyn CostCatalog>>,
    bus: EventBus,
    config: Arc<RouterConfig>,
    clock: Arc<dyn Clock>,
    sleeper: Arc<dyn Sleeper>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Unary,
    Stream,
}

/// What a successful send produced.
enum Sent {
    Response(ChatResponse),
    Stream {
        first: StreamEvent,
        rest: EventStream,
    },
}

/// A successful execution, before it is shaped for the caller.
struct Routed {
    sent: Sent,
    candidate: Candidate,
    attempts: Vec<Attempt>,
    omitted_messages: usize,
    started: Instant,
}

/// A failed candidate waiting for its replacement to be known.
struct PendingFallback {
    from: ModelRef,
    from_account_name: String,
    reason: String,
    message: String,
}

impl Router {
    /// Build a router over the same database and event bus as `gateway`.
    pub fn new(db: &Db, gateway: Gateway, bus: EventBus) -> Self {
        Self {
            gateway,
            stats: StatsRepo::new(db.pool().clone()),
            policies: PolicyStore::new(db.settings()),
            breakers: BreakerStore::new(db.pool().clone()),
            states: StateStore::new(db.pool().clone()),
            settings: db.settings(),
            filter: Arc::new(AllowAll),
            cost_catalog: None,
            bus,
            config: Arc::new(RouterConfig::default()),
            clock: Arc::new(SystemClock),
            sleeper: Arc::new(TokioSleeper),
        }
    }

    pub fn with_config(mut self, config: RouterConfig) -> Self {
        self.config = Arc::new(config);
        self
    }

    /// Replace the time source (tests).
    pub fn with_clock(mut self, clock: Arc<dyn Clock>) -> Self {
        self.clock = clock;
        self
    }

    /// Replace how the router waits between retries (tests).
    pub fn with_sleeper(mut self, sleeper: Arc<dyn Sleeper>) -> Self {
        self.sleeper = sleeper;
        self
    }

    pub fn config(&self) -> &RouterConfig {
        &self.config
    }

    pub fn gateway(&self) -> &Gateway {
        &self.gateway
    }

    pub(crate) fn bus(&self) -> &EventBus {
        &self.bus
    }

    /// The injected clock's current time.
    pub(crate) fn now(&self) -> DateTime<Utc> {
        self.clock.now()
    }

    /// Built-in and custom routing policies.
    pub fn policies(&self) -> &PolicyStore {
        &self.policies
    }

    /// Apply the policy with this id to a request (see [`crate::RoutingPolicy::apply`]).
    pub async fn apply_policy(
        &self,
        policy_id: &str,
        request: RoutingRequest,
    ) -> Result<RoutingRequest, RouterError> {
        Ok(self.policies.get(policy_id).await?.apply(request))
    }

    // ---- performance intelligence ---------------------------------------

    /// Feedback from the task engine: did the work this model produced for
    /// this kind of task pass verification? Feeds the reliability score.
    pub async fn record_task_outcome(
        &self,
        model: &ModelRef,
        task_kind: &str,
        verified_success: bool,
    ) -> Result<(), RouterError> {
        // Surface a removed account as "not found" rather than a foreign-key error.
        self.gateway.account(model.account_id).await?;
        Ok(self
            .stats
            .record_task_outcome(model, task_kind, verified_success)
            .await?)
    }

    /// Measured performance per model for one task kind, or for all kinds with `None`.
    pub async fn model_stats(
        &self,
        task_kind: Option<&str>,
    ) -> Result<Vec<ModelStats>, RouterError> {
        Ok(self.stats.list(task_kind).await?)
    }

    // ---- deciding --------------------------------------------------------

    /// Capture everything selection needs. `now` comes from the injected clock.
    pub async fn snapshot(&self, task_kind: &str) -> Result<Snapshot, RouterError> {
        let now = self.clock.now();
        let accounts = self.gateway.accounts().await?;
        let models = self.gateway.models(None).await?;
        let stats = self.stats.list(Some(task_kind)).await?;
        let mut month_spend_usd = HashMap::new();
        // Spend is only needed to enforce limits; skip the query when none is set.
        if accounts.iter().any(|a| a.monthly_limit_usd.is_some()) {
            for row in self
                .gateway
                .usage()
                .breakdown(month_start(now), UsageGroup::Account)
                .await?
            {
                match row.key.parse::<AccountId>() {
                    Ok(id) => {
                        month_spend_usd.insert(id, row.summary.known_cost_usd);
                    }
                    Err(_) => {
                        tracing::warn!(key = %row.key, "usage row with an unparsable account id ignored for spend limits")
                    }
                }
            }
        }
        Ok(Snapshot {
            accounts,
            models,
            stats,
            month_spend_usd,
            now,
        })
    }

    /// Selection with router cooldowns applied.
    async fn select(
        &self,
        request: &RoutingRequest,
        streaming: bool,
    ) -> Result<Selection, RouterError> {
        Ok(self.routed_selection(request, streaming).await?.selection)
    }

    /// Which model would serve this request and why, without sending anything.
    pub async fn explain(
        &self,
        request: &RoutingRequest,
    ) -> Result<RoutingExplanation, RouterError> {
        self.explain_mode(request, false).await
    }

    /// Like [`Router::explain`], for a request that will be streamed.
    pub async fn explain_stream(
        &self,
        request: &RoutingRequest,
    ) -> Result<RoutingExplanation, RouterError> {
        self.explain_mode(request, true).await
    }

    async fn explain_mode(
        &self,
        request: &RoutingRequest,
        streaming: bool,
    ) -> Result<RoutingExplanation, RouterError> {
        let Selection {
            requirements,
            candidates,
            exclusions,
        } = self.select(request, streaming).await?;
        let summary = match candidates.first() {
            Some(top) => format!(
                "Would use {} on \"{}\" (score {:.2}); {} alternative(s), {} model(s) excluded.",
                top.model_name,
                top.account_name,
                top.score,
                candidates.len() - 1,
                exclusions.len()
            ),
            None => NoRoute {
                exclusions: exclusions.clone(),
            }
            .to_string(),
        };
        Ok(RoutingExplanation {
            task_kind: request.normalized_task_kind(),
            requirements,
            chosen: candidates.first().map(Candidate::model_ref),
            candidates,
            exclusions,
            summary,
        })
    }

    // ---- executing -------------------------------------------------------

    /// Route and send a chat request, falling back across candidates as
    /// described in the module docs.
    pub async fn chat(&self, request: &RoutingRequest) -> Result<RoutedResponse, RouterError> {
        let routed = self.execute(request, Mode::Unary).await?;
        let Routed {
            sent,
            candidate,
            attempts,
            omitted_messages,
            started,
        } = routed;
        let response = match sent {
            Sent::Response(r) => r,
            // `send` returns the variant matching the mode it was given.
            Sent::Stream { .. } => {
                return Err(RouterError::InvalidRequest(
                    "internal: stream produced for a unary chat".into(),
                ));
            }
        };
        let outcome = success_outcome(&candidate, response.usage, started);
        self.record_stats(&candidate.model_ref(), &request.task_kind, &outcome)
            .await;
        Ok(RoutedResponse {
            response,
            account_id: candidate.account_id,
            model_id: candidate.model_id,
            attempts,
            omitted_messages,
        })
    }

    /// Streaming variant of [`Router::chat`]. Fallback is only possible before
    /// the first event is yielded; after that, errors arrive in the stream.
    pub async fn chat_stream(&self, request: &RoutingRequest) -> Result<RoutedStream, RouterError> {
        let routed = self.execute(request, Mode::Stream).await?;
        let Routed {
            sent,
            candidate,
            attempts,
            omitted_messages,
            started,
        } = routed;
        let (first, rest) = match sent {
            Sent::Stream { first, rest } => (first, rest),
            Sent::Response(_) => {
                return Err(RouterError::InvalidRequest(
                    "internal: unary response produced for a stream".into(),
                ));
            }
        };

        // Record the outcome when the stream settles (completes or errors).
        let (this, model, task_kind, cand) = (
            self.clone(),
            candidate.model_ref(),
            request.task_kind.clone(),
            candidate.clone(),
        );
        let mut settled = false;
        let stream = futures::stream::once(async move { Ok(first) })
            .chain(rest)
            .then(move |event| {
                let outcome = match &event {
                    Ok(StreamEvent::Completed { response }) if !settled => {
                        Some(success_outcome(&cand, response.usage, started))
                    }
                    Err(e) if !settled && counts_against_model(e.class()) => {
                        Some(failure_outcome(started))
                    }
                    _ => None,
                };
                settled |= matches!(&event, Ok(StreamEvent::Completed { .. }) | Err(_));
                let (this, model, task_kind) = (this.clone(), model.clone(), task_kind.clone());
                async move {
                    if let Some(outcome) = outcome {
                        this.record_stats(&model, &task_kind, &outcome).await;
                    }
                    event
                }
            })
            .boxed();
        Ok(RoutedStream {
            account_id: candidate.account_id,
            model_id: candidate.model_id,
            attempts,
            omitted_messages,
            stream,
        })
    }

    /// The fallback loop shared by unary and streaming chat.
    async fn execute(&self, request: &RoutingRequest, mode: Mode) -> Result<Routed, RouterError> {
        if request.chat.messages.is_empty() {
            return Err(RouterError::InvalidRequest(
                "the conversation has no messages".into(),
            ));
        }
        let cfg = &*self.config;
        let routed = self.routed_selection(request, mode == Mode::Stream).await?;
        let breakers = routed.breakers;
        let requirements = routed.selection.requirements.clone();
        let mut queue = routed.selection.into_candidates()?;

        // A deadline too large to represent means "no deadline".
        let deadline = chrono::Duration::from_std(cfg.deadline)
            .ok()
            .and_then(|budget| self.clock.now().checked_add_signed(budget))
            .unwrap_or(DateTime::<Utc>::MAX_UTC);
        let mut attempts: Vec<Attempt> = Vec::new();
        let mut calls: u32 = 0;
        let mut skipped_accounts: HashSet<AccountId> = HashSet::new();
        let mut pending: Option<PendingFallback> = None;
        let mut last_error: Option<String> = None;

        let mut next = 0;
        while next < queue.len() {
            let candidate = &queue[next].clone();
            next += 1;
            if skipped_accounts.contains(&candidate.account_id) {
                continue;
            }
            // A half-open breaker lets a bounded number of real requests through.
            if self
                .claim_trials(candidate, &breakers, self.clock.now())
                .await?
                .is_some()
            {
                continue;
            }
            let model = candidate.model_ref();
            let original = ChatRequest {
                model: candidate.model_id.clone(),
                ..request.chat.clone()
            };
            let fail_over = |reason: &str, message: String| PendingFallback {
                from: model.clone(),
                from_account_name: candidate.account_name.clone(),
                reason: reason.to_string(),
                message,
            };

            // Trim the conversation up front when selection said it will not fit.
            let (mut chat, mut omitted) = (original.clone(), 0usize);
            if candidate.needs_context_fitting {
                let budget = candidate
                    .context_window
                    .unwrap_or(0)
                    .saturating_sub(requirements.reserved_output_tokens);
                match fit_request(&original, budget, cfg.selection.fit) {
                    Ok(FittedRequest {
                        request,
                        omitted_messages,
                        ..
                    }) => (chat, omitted) = (request, omitted_messages),
                    Err(e) => {
                        attempts.push(Attempt {
                            account_id: candidate.account_id,
                            model_id: candidate.model_id.clone(),
                            outcome: AttemptOutcome::Skipped,
                            error_kind: Some("context_cannot_fit".into()),
                            error_message: Some(e.to_string()),
                            latency_ms: 0,
                            omitted_messages: 0,
                            retry_after_ms: None,
                        });
                        last_error = Some(e.to_string());
                        pending.get_or_insert(fail_over("context_cannot_fit", e.to_string()));
                        continue;
                    }
                }
            }

            let mut retries = 0u32;
            let mut shrunk = false;
            loop {
                if calls >= cfg.max_attempts {
                    return Err(RouterError::Exhausted {
                        reason: ExhaustedReason::AttemptCap,
                        attempts,
                        last_error,
                    });
                }
                if self.clock.now() >= deadline {
                    return Err(RouterError::Exhausted {
                        reason: ExhaustedReason::Deadline,
                        attempts,
                        last_error,
                    });
                }
                if let Some(fallback) = pending.take() {
                    self.publish_fallback(&fallback, candidate, request);
                }

                calls += 1;
                let started = Instant::now();
                let result = self
                    .send(mode, candidate.account_id, &chat, &request.ctx)
                    .await;
                let latency_ms = elapsed_ms(started);
                let failed = |kind: &str, message: String, retry_after: Option<Duration>| Attempt {
                    account_id: candidate.account_id,
                    model_id: candidate.model_id.clone(),
                    outcome: AttemptOutcome::Failed,
                    error_kind: Some(kind.to_string()),
                    error_message: Some(message),
                    latency_ms,
                    omitted_messages: omitted,
                    retry_after_ms: retry_after
                        .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX)),
                };

                let error = match result {
                    Ok(sent) => {
                        attempts.push(Attempt {
                            account_id: candidate.account_id,
                            model_id: candidate.model_id.clone(),
                            outcome: AttemptOutcome::Success,
                            error_kind: None,
                            error_message: None,
                            latency_ms,
                            omitted_messages: omitted,
                            retry_after_ms: None,
                        });
                        self.note_success(candidate, &breakers).await;
                        return Ok(Routed {
                            sent,
                            candidate: candidate.clone(),
                            attempts,
                            omitted_messages: omitted,
                            started,
                        });
                    }
                    Err(GatewayError::Provider(error)) => error,
                    // The database is failing: no other candidate can work either.
                    Err(GatewayError::Storage(e)) => return Err(RouterError::Storage(e)),
                    // The account itself is unusable (removed mid-request,
                    // credential store failure, misconfigured): leave it.
                    Err(other) => {
                        let message = other.to_string();
                        attempts.push(failed("gateway", message.clone(), None));
                        last_error = Some(message.clone());
                        skipped_accounts.insert(candidate.account_id);
                        prefer_same_model(&mut queue[next..], candidate);
                        pending = Some(fail_over("gateway", message));
                        break;
                    }
                };

                let class = error.class();
                attempts.push(failed(error.kind(), error.to_string(), error.retry_after()));
                last_error = Some(error.to_string());
                if counts_against_model(class) {
                    self.record_stats(&model, &request.task_kind, &failure_outcome(started))
                        .await;
                }

                match class {
                    FailureClass::Fatal => return Err(RouterError::Fatal { error, attempts }),
                    FailureClass::Transient => {
                        if retries < cfg.max_retries_per_candidate
                            && let Some(wait) = self.retry_wait(&error, retries, deadline)
                        {
                            retries += 1;
                            self.sleeper.sleep(wait).await;
                            continue;
                        }
                        // Giving up on this candidate. If the gateway has put the
                        // account into a cooldown, its other models go too.
                        if !self.account_usable(candidate.account_id).await? {
                            skipped_accounts.insert(candidate.account_id);
                        }
                    }
                    FailureClass::AccountUnavailable => {
                        skipped_accounts.insert(candidate.account_id);
                    }
                    FailureClass::ModelIncompatible => {
                        if matches!(error, ProviderError::ContextTooLong(_))
                            && !shrunk
                            && request.allow_context_fitting
                        {
                            shrunk = true;
                            if let Some(fitted) =
                                self.shrink(&original, &chat, candidate, &requirements)
                            {
                                (chat, omitted) = (fitted.request, fitted.omitted_messages);
                                continue;
                            }
                        }
                    }
                }
                // Count it against the breakers; on an account problem let
                // another account serve the same model next.
                let report = FailureReport::from(&error);
                self.note_failure(candidate, &report).await;
                if FailureKind::rotates_account(report.kind) {
                    prefer_same_model(&mut queue[next..], candidate);
                }
                pending = Some(fail_over(error.kind(), error.to_string()));
                break;
            }
        }
        Err(RouterError::Exhausted {
            reason: ExhaustedReason::AllCandidatesFailed,
            attempts,
            last_error,
        })
    }

    /// One call through the gateway. For a stream this includes waiting for
    /// the first event, so that an immediate failure can still fall back.
    async fn send(
        &self,
        mode: Mode,
        account: AccountId,
        chat: &ChatRequest,
        ctx: &CallContext,
    ) -> Result<Sent, GatewayError> {
        match mode {
            Mode::Unary => Ok(Sent::Response(self.gateway.chat(account, chat, ctx).await?)),
            Mode::Stream => {
                let mut rest = self.gateway.chat_stream(account, chat, ctx).await?;
                match rest.next().await {
                    Some(Ok(first)) => Ok(Sent::Stream { first, rest }),
                    Some(Err(e)) => Err(GatewayError::Provider(e)),
                    None => Err(GatewayError::Provider(ProviderError::Network(
                        "the stream closed before producing any event".into(),
                    ))),
                }
            }
        }
    }

    /// How long to wait before retrying the same candidate, or `None` to move
    /// on (the provider asked for a long wait, or the deadline would pass).
    fn retry_wait(
        &self,
        error: &ProviderError,
        retries: u32,
        deadline: DateTime<Utc>,
    ) -> Option<Duration> {
        let cfg = &*self.config;
        let wait = match error.retry_after() {
            Some(asked) if asked <= cfg.max_retry_after => asked,
            Some(_) => return None,
            None => {
                let doubled = cfg
                    .base_backoff
                    .saturating_mul(2u32.saturating_pow(retries.min(16)));
                let capped = doubled.min(cfg.max_backoff);
                capped.mul_f64(1.0 + cfg.jitter.clamp(0.0, 1.0) * random_unit())
            }
        };
        let wake = self
            .clock
            .now()
            .checked_add_signed(chrono::Duration::from_std(wait).ok()?)?;
        (wake < deadline).then_some(wait)
    }

    /// After a "context too long" rejection: trim the original conversation
    /// below what was just sent. `None` when it cannot be trimmed further.
    fn shrink(
        &self,
        original: &ChatRequest,
        sent: &ChatRequest,
        candidate: &Candidate,
        requirements: &Requirements,
    ) -> Option<FittedRequest> {
        let cfg = &*self.config;
        let factor = cfg.context_shrink_factor.clamp(0.1, 0.95);
        let mut budget = (f64::from(sent.estimate_tokens()) * factor) as u32;
        if let Some(window) = candidate.context_window {
            budget = budget.min(window.saturating_sub(requirements.reserved_output_tokens));
        }
        match fit_request(original, budget, cfg.selection.fit) {
            Ok(fitted) if fitted.estimated_tokens < sent.estimate_tokens() => Some(fitted),
            Ok(_) => None,
            Err(e) => {
                tracing::debug!(model = %candidate.model_id, error = %e, "conversation cannot be trimmed further");
                None
            }
        }
    }

    /// Whether the account may be used right now according to persisted health.
    async fn account_usable(&self, id: AccountId) -> Result<bool, RouterError> {
        match self.gateway.account(id).await {
            Ok(account) => Ok(account.is_usable_at(self.clock.now())),
            Err(GatewayError::AccountNotFound(_)) => Ok(false),
            Err(e) => Err(e.into()),
        }
    }

    fn publish_fallback(
        &self,
        fallback: &PendingFallback,
        to: &Candidate,
        request: &RoutingRequest,
    ) {
        self.bus.publish(Event::new(
            EventKind::ModelFallback,
            format!(
                "Fell back from {} on \"{}\" to {} on \"{}\": {}",
                fallback.from.model_id,
                fallback.from_account_name,
                to.model_id,
                to.account_name,
                fallback.reason
            ),
            json!({
                "from": {"account_id": fallback.from.account_id, "model": fallback.from.model_id},
                "to": {"account_id": to.account_id, "model": to.model_id},
                "reason": fallback.reason,
                "error": fallback.message,
                "task_kind": request.normalized_task_kind(),
                "employee_id": request.ctx.employee_id,
                "task_id": request.ctx.task_id,
            }),
        ));
    }

    /// Persist one measured outcome. A failure to write statistics must not
    /// fail (or discard) a model response the user has already paid for, so
    /// it is reported in the log instead of being returned.
    async fn record_stats(&self, model: &ModelRef, task_kind: &str, outcome: &RequestOutcome) {
        if let Err(e) = self.stats.record_request(model, task_kind, outcome).await {
            tracing::error!(account = %model.account_id, model = %model.model_id, error = %e, "failed to record routing statistics");
        }
    }
}

/// Failures that say something about the model's fitness for the work.
/// Account-level failures (quota, credentials) are tracked by account health
/// instead, and a fatal error is the request's fault, not the model's.
fn counts_against_model(class: FailureClass) -> bool {
    matches!(
        class,
        FailureClass::Transient | FailureClass::ModelIncompatible
    )
}

fn success_outcome(candidate: &Candidate, usage: Usage, started: Instant) -> RequestOutcome {
    RequestOutcome {
        success: true,
        latency_ms: elapsed_ms(started),
        input_tokens: usage.input_tokens,
        output_tokens: usage.output_tokens,
        cost_usd: candidate.pricing.as_ref().and_then(|p| p.cost(usage)),
    }
}

fn failure_outcome(started: Instant) -> RequestOutcome {
    RequestOutcome {
        success: false,
        latency_ms: elapsed_ms(started),
        ..Default::default()
    }
}

fn elapsed_ms(started: Instant) -> u64 {
    u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX)
}

/// Midnight UTC on the first day of `now`'s month.
fn month_start(now: DateTime<Utc>) -> DateTime<Utc> {
    NaiveDate::from_ymd_opt(now.year(), now.month(), 1)
        .and_then(|d| d.and_hms_opt(0, 0, 0))
        .map_or(now, |naive| naive.and_utc())
}

/// A pseudo-random number in `0.0..1.0` for backoff jitter. Jitter only needs
/// to de-synchronise retries, so the standard library's randomly seeded hasher
/// is enough and no RNG dependency is pulled in.
pub(crate) fn random_unit() -> f64 {
    let bits = std::collections::hash_map::RandomState::new()
        .build_hasher()
        .finish();
    (bits >> 11) as f64 / (1u64 << 53) as f64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn month_start_is_the_first_at_midnight_utc() {
        let now = DateTime::parse_from_rfc3339("2026-12-17T15:04:05Z")
            .unwrap()
            .with_timezone(&Utc);
        assert_eq!(month_start(now).to_rfc3339(), "2026-12-01T00:00:00+00:00");
    }

    #[test]
    fn jitter_source_stays_in_unit_range_and_varies() {
        let samples: Vec<f64> = (0..64).map(|_| random_unit()).collect();
        assert!(samples.iter().all(|v| (0.0..1.0).contains(v)));
        assert!(
            samples
                .iter()
                .any(|v| (v - samples[0]).abs() > f64::EPSILON)
        );
    }

    #[test]
    fn only_model_related_failures_count_against_a_model() {
        assert!(counts_against_model(FailureClass::Transient));
        assert!(counts_against_model(FailureClass::ModelIncompatible));
        assert!(!counts_against_model(FailureClass::AccountUnavailable));
        assert!(!counts_against_model(FailureClass::Fatal));
    }
}
