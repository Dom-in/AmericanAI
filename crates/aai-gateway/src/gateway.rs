//! The Gateway service: the single door through which every model request passes.

use crate::accounts::{AccountHealth, AccountRepo, AuthMethod, HealthStatus, ProviderAccount};
use crate::catalog::{Protocol, ProviderKind};
use crate::error::{FailureClass, ProviderError};
use crate::provider::{EventStream, ModelProvider};
use crate::providers::{AnthropicProvider, MockProvider, OllamaProvider, OpenAiCompatProvider};
use crate::registry::{ModelRepo, RegisteredModel};
use crate::secrets::{SecretError, SecretStore};
use crate::types::*;
use crate::usage::{CallContext, UsageRecord, UsageRepo};
use aai_core::id::AccountId;
use aai_core::{Event, EventBus, EventKind};
use aai_storage::{Db, StorageError};
use futures::StreamExt;
use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

#[derive(Debug, thiserror::Error)]
pub enum GatewayError {
    #[error(transparent)]
    Provider(#[from] ProviderError),
    #[error(transparent)]
    Storage(#[from] StorageError),
    #[error(transparent)]
    Secret(#[from] SecretError),
    #[error("account not found: {0}")]
    AccountNotFound(AccountId),
    #[error("invalid account: {0}")]
    Invalid(String),
}

impl From<GatewayError> for aai_core::CoreError {
    fn from(e: GatewayError) -> Self {
        match e {
            GatewayError::AccountNotFound(id) => Self::not_found("account", id),
            GatewayError::Invalid(m) => Self::Invalid(m),
            GatewayError::Storage(s) => s.into(),
            other => Self::Provider(other.to_string()),
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct NewAccount {
    pub provider: ProviderKind,
    pub display_name: String,
    pub base_url: Option<String>,
    /// Written to the OS credential store; never persisted in the database.
    pub api_key: Option<String>,
    pub account_group: Option<String>,
    pub priority: Option<i64>,
    pub monthly_limit_usd: Option<f64>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct AccountPatch {
    pub display_name: Option<String>,
    /// Moving an account that has a saved key to a different server (scheme,
    /// host or port, including back to the provider default) is refused
    /// unless `api_key` carries the key for the new server in the same patch,
    /// so a saved key is never sent to a host it was not entered for.
    pub base_url: Option<Option<String>>,
    pub api_key: Option<String>,
    pub account_group: Option<Option<String>>,
    pub priority: Option<i64>,
    pub enabled: Option<bool>,
    pub monthly_limit_usd: Option<Option<f64>>,
    /// `Some(None)` sets the account back to auto.
    #[serde(default)]
    pub default_model: Option<Option<String>>,
}

#[derive(Debug, Clone, Serialize)]
pub struct DiscoveryReport {
    pub account_id: AccountId,
    pub models_found: usize,
}

#[derive(Clone)]
pub struct Gateway {
    inner: Arc<Inner>,
}

struct Inner {
    accounts: AccountRepo,
    models: ModelRepo,
    usage: UsageRepo,
    secrets: Arc<dyn SecretStore>,
    bus: EventBus,
    client: reqwest::Client,
    providers: RwLock<HashMap<AccountId, Arc<dyn ModelProvider>>>,
}

impl Gateway {
    pub fn new(db: &Db, secrets: Arc<dyn SecretStore>, bus: EventBus) -> Self {
        Self {
            inner: Arc::new(Inner {
                accounts: AccountRepo::new(db.pool().clone()),
                models: ModelRepo::new(db.pool().clone()),
                usage: UsageRepo::new(db.pool().clone()),
                secrets,
                bus,
                client: crate::http::client(),
                providers: RwLock::new(HashMap::new()),
            }),
        }
    }

    pub fn usage(&self) -> &UsageRepo {
        &self.inner.usage
    }

    // ---- accounts -------------------------------------------------------

    pub async fn add_account(&self, new: NewAccount) -> Result<ProviderAccount, GatewayError> {
        let d = new.provider.descriptor();
        let name = new.display_name.trim();
        if name.is_empty() {
            return Err(GatewayError::Invalid("display name is required".into()));
        }
        let base_url = new
            .base_url
            .map(|u| u.trim().to_string())
            .filter(|u| !u.is_empty());
        if let Some(u) = &base_url {
            validate_url(u)?;
        }
        if d.protocol != Protocol::Mock && base_url.is_none() && d.default_base_url.is_none() {
            return Err(GatewayError::Invalid(
                "a base URL is required for this provider".into(),
            ));
        }
        let key = new
            .api_key
            .map(|k| k.trim().to_string())
            .filter(|k| !k.is_empty());
        if d.requires_api_key && key.is_none() {
            return Err(GatewayError::Invalid(format!(
                "{} requires an API key",
                d.name
            )));
        }
        let now = aai_core::now();
        let account = ProviderAccount {
            id: AccountId::new(),
            provider: new.provider,
            display_name: name.to_string(),
            auth_method: if key.is_some() {
                AuthMethod::ApiKey
            } else {
                AuthMethod::None
            },
            base_url,
            has_secret: key.is_some(),
            account_group: new.account_group.filter(|g| !g.trim().is_empty()),
            priority: new.priority.unwrap_or(100),
            enabled: true,
            monthly_limit_usd: new.monthly_limit_usd,
            default_model: None,
            health: AccountHealth::default(),
            created_at: now,
            updated_at: now,
        };
        if let Some(k) = &key {
            self.inner.secrets.set(&account.secret_ref(), k)?;
        }
        if let Err(e) = self.inner.accounts.insert(&account).await {
            // Do not leave an orphaned secret behind.
            let _ = self.inner.secrets.delete(&account.secret_ref());
            return Err(e.into());
        }
        self.inner.bus.publish(Event::new(
            EventKind::AccountConnected,
            format!("Connected {} account \"{}\"", d.name, account.display_name),
            json!({"account_id": account.id, "provider": account.provider}),
        ));
        Ok(account)
    }

    pub async fn update_account(
        &self,
        id: AccountId,
        patch: AccountPatch,
    ) -> Result<ProviderAccount, GatewayError> {
        let mut a = self.account(id).await?;
        let previous_server = a.effective_base_url();
        let new_key = patch
            .api_key
            .map(|k| k.trim().to_string())
            .filter(|k| !k.is_empty());
        if let Some(n) = patch.display_name {
            if n.trim().is_empty() {
                return Err(GatewayError::Invalid("display name is required".into()));
            }
            a.display_name = n.trim().to_string();
        }
        if let Some(u) = patch.base_url {
            let u = u.map(|u| u.trim().to_string()).filter(|u| !u.is_empty());
            if let Some(u) = &u {
                validate_url(u)?;
            }
            a.base_url = u;
            let d = a.provider.descriptor();
            if d.protocol != Protocol::Mock && a.effective_base_url().is_none() {
                return Err(GatewayError::Invalid(format!(
                    "{} needs a base URL",
                    d.name
                )));
            }
        }
        // The stored key was given for one server. Never let it follow the
        // account to another one: moving to a different server (scheme, host
        // or port) needs the key entered again in the same change.
        if a.has_secret
            && new_key.is_none()
            && !same_server(
                previous_server.as_deref(),
                a.effective_base_url().as_deref(),
            )
        {
            return Err(GatewayError::Invalid(KEY_NEEDED_FOR_NEW_SERVER.into()));
        }
        if let Some(k) = new_key {
            self.inner.secrets.set(&a.secret_ref(), &k)?;
            a.has_secret = true;
            a.auth_method = AuthMethod::ApiKey;
            // New credentials: give the account a fresh start.
            a.health = AccountHealth::default();
        }
        if let Some(g) = patch.account_group {
            a.account_group = g.filter(|g| !g.trim().is_empty());
        }
        if let Some(p) = patch.priority {
            a.priority = p;
        }
        if let Some(e) = patch.enabled {
            a.enabled = e;
        }
        if let Some(l) = patch.monthly_limit_usd {
            a.monthly_limit_usd = l;
        }
        if let Some(m) = patch.default_model {
            let m = m.map(|m| m.trim().to_string()).filter(|m| !m.is_empty());
            if let Some(model) = &m {
                // Only a model this account is known to offer can be its default.
                let known = self
                    .inner
                    .models
                    .list(Some(id))
                    .await?
                    .iter()
                    .any(|r| &r.info.model_id == model);
                if !known {
                    return Err(GatewayError::Invalid(format!(
                        "\"{model}\" is not a known model for this account; discover models or add it manually first"
                    )));
                }
            }
            a.default_model = m;
        }
        self.inner.accounts.update(&a).await?;
        self.inner.providers.write().remove(&id);
        self.inner.bus.publish(Event::new(
            EventKind::AccountUpdated,
            format!("Updated account \"{}\"", a.display_name),
            json!({"account_id": id}),
        ));
        Ok(a)
    }

    pub async fn remove_account(&self, id: AccountId) -> Result<(), GatewayError> {
        let a = self.account(id).await?;
        self.inner.accounts.delete(id).await?;
        self.inner.secrets.delete(&a.secret_ref())?;
        self.inner.providers.write().remove(&id);
        self.inner.bus.publish(Event::new(
            EventKind::AccountRemoved,
            format!("Removed account \"{}\"", a.display_name),
            json!({"account_id": id}),
        ));
        Ok(())
    }

    pub async fn account(&self, id: AccountId) -> Result<ProviderAccount, GatewayError> {
        self.inner
            .accounts
            .get(id)
            .await?
            .ok_or(GatewayError::AccountNotFound(id))
    }

    pub async fn accounts(&self) -> Result<Vec<ProviderAccount>, GatewayError> {
        Ok(self.inner.accounts.list().await?)
    }

    // ---- providers ------------------------------------------------------

    /// Replace the provider behind an account with a scripted mock (tests).
    pub fn install_provider(&self, id: AccountId, provider: Arc<dyn ModelProvider>) {
        self.inner.providers.write().insert(id, provider);
    }

    fn provider(&self, a: &ProviderAccount) -> Result<Arc<dyn ModelProvider>, GatewayError> {
        if let Some(p) = self.inner.providers.read().get(&a.id) {
            return Ok(p.clone());
        }
        let d = a.provider.descriptor();
        let key = if a.has_secret {
            self.inner.secrets.get(&a.secret_ref())?
        } else {
            None
        };
        if d.requires_api_key && key.is_none() {
            return Err(ProviderError::MissingCredential(format!(
                "no stored API key for \"{}\"",
                a.display_name
            ))
            .into());
        }
        let url = a.effective_base_url();
        let client = self.inner.client.clone();
        let need_url = || {
            url.clone()
                .ok_or_else(|| GatewayError::Invalid("account has no base URL".into()))
        };
        let p: Arc<dyn ModelProvider> = match d.protocol {
            Protocol::AnthropicMessages => Arc::new(AnthropicProvider::new(
                client,
                &need_url()?,
                key.unwrap_or_default(),
            )),
            Protocol::Ollama => Arc::new(OllamaProvider::new(client, &need_url()?)),
            Protocol::OpenAiChat => Arc::new(
                OpenAiCompatProvider::new(client, &need_url()?, key)
                    .with_max_completion_tokens(a.provider == ProviderKind::OpenAi)
                    .local(d.local),
            ),
            Protocol::Mock => Arc::new(MockProvider::new(&["mock-fast", "mock-smart"])),
        };
        self.inner.providers.write().insert(a.id, p.clone());
        Ok(p)
    }

    // ---- models ---------------------------------------------------------

    /// Ask the account which models it offers and sync the registry.
    /// Also serves as the connection test: health is updated either way.
    pub async fn discover_models(&self, id: AccountId) -> Result<DiscoveryReport, GatewayError> {
        let a = self.account(id).await?;
        let provider = self.provider(&a)?;
        match provider.list_models().await {
            Ok(models) => {
                self.inner.models.sync(id, &models).await?;
                self.note_success(&a).await?;
                self.inner.bus.publish(Event::new(
                    EventKind::ModelsDiscovered,
                    format!(
                        "Discovered {} models on \"{}\"",
                        models.len(),
                        a.display_name
                    ),
                    json!({"account_id": id, "count": models.len()}),
                ));
                Ok(DiscoveryReport {
                    account_id: id,
                    models_found: models.len(),
                })
            }
            Err(e) => {
                self.note_failure(&a, &e).await?;
                Err(e.into())
            }
        }
    }

    pub async fn add_manual_model(
        &self,
        id: AccountId,
        model_id: &str,
    ) -> Result<(), GatewayError> {
        let a = self.account(id).await?;
        let model_id = model_id.trim();
        if model_id.is_empty() {
            return Err(GatewayError::Invalid("model id is required".into()));
        }
        let mut info = ModelInfo::basic(model_id);
        if a.provider.descriptor().local {
            info.pricing = Some(Pricing {
                input_per_mtok: 0.0,
                output_per_mtok: 0.0,
                source: InfoSource::Local,
            });
        }
        Ok(self.inner.models.add_manual(id, &info).await?)
    }

    pub async fn set_model_overrides(
        &self,
        id: AccountId,
        model_id: &str,
        o: &ModelOverrides,
    ) -> Result<(), GatewayError> {
        if !self.inner.models.set_overrides(id, model_id, o).await? {
            return Err(GatewayError::Invalid(format!(
                "model {model_id} is not registered for this account"
            )));
        }
        Ok(())
    }

    pub async fn models(
        &self,
        account: Option<AccountId>,
    ) -> Result<Vec<RegisteredModel>, GatewayError> {
        Ok(self.inner.models.list(account).await?)
    }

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
        let provider = self.provider(&a)?;
        let started = Instant::now();
        let result = provider.chat(req).await;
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
        let provider = self.provider(&a)?;
        let started = Instant::now();
        let stream = match provider.chat_stream(req).await {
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

    async fn finish(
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
                   "error_kind": rec.error_kind, "employee_id": ctx.employee_id, "task_id": ctx.task_id}),
        ));
        Ok(())
    }

    // ---- health ---------------------------------------------------------

    async fn note_success(&self, a: &ProviderAccount) -> Result<(), GatewayError> {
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

    async fn note_failure(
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

    fn publish_health(&self, a: &ProviderAccount, h: &AccountHealth) {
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
}

/// Exponential backoff: 15s, 30s, 60s ... capped at 15 minutes.
fn backoff_secs(failures: u32) -> i64 {
    (15i64 << failures.saturating_sub(1).min(6)).min(900)
}

/// Refusal when an account with a saved key is pointed at another server
/// without a new key. Shown to the user as is.
pub const KEY_NEEDED_FOR_NEW_SERVER: &str = "This account has a saved API key, and it is only sent to the server it was entered for. To use a different server address, enter the API key for the new server in the same change.";

/// Whether two base URLs reach the same server: same scheme, host and port.
/// A different path on the same server is the same server.
fn same_server(a: Option<&str>, b: Option<&str>) -> bool {
    let origin = |u: Option<&str>| {
        u.and_then(|u| reqwest::Url::parse(u).ok())
            .map(|u| u.origin().ascii_serialization())
    };
    match (origin(a), origin(b)) {
        (Some(x), Some(y)) => x == y,
        (None, None) => a == b,
        _ => false,
    }
}

fn validate_url(u: &str) -> Result<(), GatewayError> {
    match reqwest::Url::parse(u) {
        Ok(url) if matches!(url.scheme(), "http" | "https") && url.host().is_some() => Ok(()),
        _ => Err(GatewayError::Invalid(format!(
            "\"{u}\" is not a valid http(s) URL"
        ))),
    }
}
