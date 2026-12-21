//! The fallback loop and the single-send step it repeats.

use super::*;
use crate::context::{FittedRequest, fit_request};
use crate::error::{ExhaustedReason, RouterError};
use crate::fallback::{FailureKind, FailureReport, prefer_same_model};
use crate::request::{ModelRef, Requirements, RoutingRequest};
use crate::selection::Candidate;
use crate::stats::RequestOutcome;
use aai_core::id::AccountId;
use aai_core::{Event, EventKind};
use aai_gateway::{CallContext, ChatRequest, FailureClass, GatewayError, ProviderError};
use chrono::{DateTime, Utc};
use futures::StreamExt;
use serde_json::json;
use std::collections::HashSet;
use std::time::{Duration, Instant};

impl Router {
    /// The fallback loop shared by unary and streaming chat.
    pub(super) async fn execute(
        &self,
        request: &RoutingRequest,
        mode: Mode,
    ) -> Result<Routed, RouterError> {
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
            let mut original = ChatRequest {
                model: candidate.model_id.clone(),
                ..request.chat.clone()
            };
            // Under a cost ceiling the limit counted for this model is sent.
            if let Some(limit) =
                crate::cost_ceiling::capped_limit(request, candidate.max_output_tokens)
            {
                original.max_tokens = Some(limit);
            }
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
    pub(super) async fn send(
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
    pub(super) fn retry_wait(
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
    pub(super) fn shrink(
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
    pub(super) async fn account_usable(&self, id: AccountId) -> Result<bool, RouterError> {
        match self.gateway.account(id).await {
            Ok(account) => Ok(account.is_usable_at(self.clock.now())),
            Err(GatewayError::AccountNotFound(_)) => Ok(false),
            Err(e) => Err(e.into()),
        }
    }

    pub(super) fn publish_fallback(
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
    pub(super) async fn record_stats(
        &self,
        model: &ModelRef,
        task_kind: &str,
        outcome: &RequestOutcome,
    ) {
        if let Err(e) = self.stats.record_request(model, task_kind, outcome).await {
            tracing::error!(account = %model.account_id, model = %model.model_id, error = %e, "failed to record routing statistics");
        }
    }
}
