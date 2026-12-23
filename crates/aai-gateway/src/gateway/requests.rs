//! Chat requests, usage recording and account health.

use super::*;

impl Gateway {
    // ---- requests -------------------------------------------------------

    /// Send one chat request through a specific account. Records usage and
    /// updates account health. Retrying and fallback are the router's job.
    pub async fn chat(
        &self,
        id: AccountId,
        req: &ChatRequest,
        ctx: &CallContext,
    ) -> Result<ChatResponse, GatewayError> {
        let a = self.account(id).await?;
        self.check_plan_use(&a, ctx).await?;
        let provider = self.provider(&a)?;
        self.recheck_local(&a).await?;
        let req = &*self.fit_effort(&a, req, ctx).await?;
        let window = self.context_for(&a, &req.model).await?;
        let started = Instant::now();
        let result = match window {
            Some(w) => provider.chat_within(req, w).await,
            None => provider.chat(req).await,
        };
        self.finish(
            &a,
            &req.model,
            ctx,
            started,
            result.as_ref().map(|r| r.usage).map_err(Clone::clone),
        )
        .await?;
        Ok(result?)
    }

    /// Streaming variant. Usage is recorded when the stream completes or fails.
    pub async fn chat_stream(
        &self,
        id: AccountId,
        req: &ChatRequest,
        ctx: &CallContext,
    ) -> Result<EventStream, GatewayError> {
        let a = self.account(id).await?;
        self.check_plan_use(&a, ctx).await?;
        let provider = self.provider(&a)?;
        self.recheck_local(&a).await?;
        let req = &*self.fit_effort(&a, req, ctx).await?;
        let window = self.context_for(&a, &req.model).await?;
        let started = Instant::now();
        let opened = match window {
            Some(w) => provider.chat_stream_within(req, w).await,
            None => provider.chat_stream(req).await,
        };
        let stream = match opened {
            Ok(s) => s,
            Err(e) => {
                self.finish(&a, &req.model, ctx, started, Err(e.clone()))
                    .await?;
                return Err(e.into());
            }
        };
        let (this, model, ctx) = (self.clone(), req.model.clone(), ctx.clone());
        let mut settled = false;
        Ok(stream
            .then(move |ev| {
                let (this, a, model, ctx) = (this.clone(), a.clone(), model.clone(), ctx.clone());
                let outcome = match &ev {
                    Ok(StreamEvent::Completed { response }) if !settled => Some(Ok(response.usage)),
                    Err(e) if !settled => Some(Err(e.clone())),
                    _ => None,
                };
                settled |= outcome.is_some();
                async move {
                    if let Some(outcome) = outcome
                        && let Err(e) = this.finish(&a, &model, &ctx, started, outcome).await
                    {
                        tracing::error!(error = %e, "failed to record streamed usage");
                    }
                    ev
                }
            })
            .boxed())
    }

    pub(super) async fn finish(
        &self,
        a: &ProviderAccount,
        model: &str,
        ctx: &CallContext,
        started: Instant,
        outcome: Result<Usage, ProviderError>,
    ) -> Result<(), GatewayError> {
        let latency_ms = started.elapsed().as_millis() as u64;
        let mut rec = UsageRecord {
            account_id: a.id,
            model_id: model.to_string(),
            ctx: ctx.clone(),
            input_tokens: None,
            output_tokens: None,
            cache_read_tokens: None,
            cache_write_tokens: None,
            cost_usd: None,
            latency_ms,
            success: outcome.is_ok(),
            error_kind: None,
            error_message: None,
        };
        match &outcome {
            Ok(usage) => {
                rec.input_tokens = usage.input_tokens;
                rec.output_tokens = usage.output_tokens;
                rec.cache_read_tokens = usage.cache_read_tokens;
                rec.cache_write_tokens = usage.cache_write_tokens;
                let pricing = self
                    .inner
                    .models
                    .list(Some(a.id))
                    .await?
                    .into_iter()
                    .find(|m| m.info.model_id == model)
                    .and_then(|m| m.info.pricing);
                rec.cost_usd = pricing.and_then(|p| p.cost(*usage));
                self.inner.models.mark_verified(a.id, model).await?;
                self.note_success(a).await?;
            }
            Err(e) => {
                rec.error_kind = Some(e.kind().to_string());
                rec.error_message = Some(e.to_string());
                self.note_failure(a, e).await?;
            }
        }
        self.inner.usage.record(&rec).await?;
        self.inner.bus.publish(Event::new(
            EventKind::ModelRequestCompleted,
            format!("{} request to {} via \"{}\"", if rec.success { "Completed" } else { "Failed" }, model, a.display_name),
            json!({"account_id": a.id, "model": model, "success": rec.success, "latency_ms": latency_ms,
                   "input_tokens": rec.input_tokens, "output_tokens": rec.output_tokens, "cost_usd": rec.cost_usd,
                   "cache_read_tokens": rec.cache_read_tokens, "cache_write_tokens": rec.cache_write_tokens,
                   "error_kind": rec.error_kind, "employee_id": ctx.employee_id, "task_id": ctx.task_id}),
        ));
        Ok(())
    }

    // ---- health ---------------------------------------------------------

    pub(super) async fn note_success(&self, a: &ProviderAccount) -> Result<(), GatewayError> {
        let changed = a.health.status != HealthStatus::Healthy;
        let h = AccountHealth {
            status: HealthStatus::Healthy,
            last_success_at: Some(aai_core::now()),
            consecutive_failures: 0,
            unavailable_until: None,
            ..a.health.clone()
        };
        self.inner.accounts.set_health(a.id, &h).await?;
        if changed {
            self.publish_health(a, &h);
        }
        Ok(())
    }

    pub(super) async fn note_failure(
        &self,
        a: &ProviderAccount,
        e: &ProviderError,
    ) -> Result<(), GatewayError> {
        // Failures caused by the request or model say nothing about the account.
        let class = e.class();
        if matches!(class, FailureClass::Fatal | FailureClass::ModelIncompatible) {
            return Ok(());
        }
        let now = aai_core::now();
        let failures = a.health.consecutive_failures + 1;
        let (status, cooldown_secs) = match (class, e) {
            // A local server that is switched off: short cooldown, and the
            // port is re-checked before the account is used again (GW-15).
            (_, e) if e.is_local_server_down() || e.is_device_offline() => {
                (HealthStatus::Unavailable, LOCAL_RECHECK_SECS)
            }
            // Credentials/quota: stay unavailable until the user fixes it or the cooldown lapses.
            (FailureClass::AccountUnavailable, ProviderError::QuotaExhausted(_)) => {
                (HealthStatus::Unavailable, 3600)
            }
            (FailureClass::AccountUnavailable, _) => (HealthStatus::Unavailable, 6 * 3600),
            (_, ProviderError::RateLimited { retry_after }) => (
                HealthStatus::Degraded,
                retry_after.map_or(backoff_secs(failures), |d| {
                    d.as_secs().clamp(1, 3600) as i64
                }),
            ),
            // Transient: only open the circuit after repeated failures.
            _ if failures >= 3 => (HealthStatus::Unavailable, backoff_secs(failures)),
            _ => (HealthStatus::Degraded, 0),
        };
        let h = AccountHealth {
            status,
            last_success_at: a.health.last_success_at,
            last_error_at: Some(now),
            last_error_kind: Some(e.kind().to_string()),
            last_error: Some(e.to_string()),
            consecutive_failures: failures,
            unavailable_until: (cooldown_secs > 0)
                .then(|| now + chrono::Duration::seconds(cooldown_secs)),
        };
        self.inner.accounts.set_health(a.id, &h).await?;
        if h.status != a.health.status {
            self.publish_health(a, &h);
        }
        Ok(())
    }

    pub(super) fn publish_health(&self, a: &ProviderAccount, h: &AccountHealth) {
        self.inner.bus.publish(Event::new(
            EventKind::AccountHealthChanged,
            format!("Account \"{}\" is now {:?}", a.display_name, h.status).to_lowercase(),
            json!({"account_id": a.id, "status": h.status, "error_kind": h.last_error_kind, "unavailable_until": h.unavailable_until}),
        ));
    }

    /// Manually clear a cooldown (e.g. after the user tops up credit).
    pub async fn reset_health(&self, id: AccountId) -> Result<(), GatewayError> {
        let a = self.account(id).await?;
        self.inner
            .accounts
            .set_health(id, &AccountHealth::default())
            .await?;
        self.publish_health(&a, &AccountHealth::default());
        Ok(())
    }

    /// An account whose local server was found switched off is re-checked
    /// with a plain TCP connect before a request is sent (GW-15). Nothing
    /// is sent to the server by the check.
    async fn recheck_local(&self, a: &ProviderAccount) -> Result<(), GatewayError> {
        let was_down = a
            .health
            .last_error
            .as_deref()
            .is_some_and(|m| m.contains(crate::error::LOCAL_SERVER_DOWN))
            && a.health.status == HealthStatus::Unavailable;
        let Some(url) = a
            .effective_base_url()
            .and_then(|u| reqwest::Url::parse(&u).ok())
            .filter(|_| was_down)
        else {
            return Ok(());
        };
        let (Some(host), Some(port)) = (url.host_str(), url.port_or_known_default()) else {
            return Ok(());
        };
        let host = host
            .trim_start_matches('[')
            .trim_end_matches(']')
            .to_string();
        let connect = tokio::net::TcpStream::connect((host.as_str(), port));
        match tokio::time::timeout(std::time::Duration::from_secs(1), connect).await {
            Ok(Ok(_)) => Ok(()),
            Ok(Err(e)) => self.still_down(a, e.to_string()).await,
            Err(_) => self.still_down(a, "no answer within 1s".into()).await,
        }
    }

    async fn still_down(&self, a: &ProviderAccount, detail: String) -> Result<(), GatewayError> {
        let e =
            ProviderError::local_server_down(format!("re-check of {}: {detail}", a.display_name));
        self.note_failure(a, &e).await?;
        Err(e.into())
    }
}

/// Cooldown after a local server was found switched off, or a paired device
/// not connected.
const LOCAL_RECHECK_SECS: i64 = 30;
