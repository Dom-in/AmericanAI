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

mod execute;
mod outcome;
mod types;

pub(crate) use outcome::random_unit;
use outcome::*;
pub use types::*;

use crate::clock::{Clock, Sleeper, SystemClock, TokioSleeper};
use crate::error::RouterError;
use crate::fallback::{AllowAll, BreakerStore, CandidateFilter, CostCatalog, StateStore};
use crate::policy::PolicyStore;
use crate::request::{ModelRef, RoutingRequest};
use crate::selection::{Candidate, NoRoute, Selection, Snapshot};
use crate::stats::{ModelStats, StatsRepo};
use aai_core::EventBus;
use aai_core::id::AccountId;
use aai_gateway::{ChatResponse, EventStream, Gateway, StreamEvent, UsageGroup};
use aai_storage::Db;
use chrono::{DateTime, Utc};
use futures::StreamExt;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

/// Gives a future that is ready when everything has to stop.
pub type StopSignal = Arc<dyn Fn() -> futures::future::BoxFuture<'static, ()> + Send + Sync>;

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
    stop: Option<StopSignal>,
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
            stop: None,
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

    /// Let `stop` end [`Self::chat`]: it is called when a request starts, and
    /// the request is dropped, retries included, once its future is ready.
    pub fn with_stop(mut self, stop: StopSignal) -> Self {
        self.stop = Some(stop);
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
        let routed = match &self.stop {
            None => self.execute(request, Mode::Unary).await?,
            Some(stop) => tokio::select! {
                biased;
                () = stop() => return Err(RouterError::Stopped),
                routed = self.execute(request, Mode::Unary) => routed?,
            },
        };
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
}
