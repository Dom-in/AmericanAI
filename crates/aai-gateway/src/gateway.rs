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

mod build;
mod chatgpt;
mod connection;
mod context;
mod devices;
mod effort;
mod models;
mod probe;
mod requests;

pub use chatgpt::{BACKGROUND_USE_NOT_ALLOWED, PLAN_IS_THE_OWNERS};
pub use connection::{
    ConnectionTestOptions, ConnectionTestPlan, ConnectionTestReport, PAID_TEST_NEEDS_CONSENT,
    TestBilling,
};
pub use devices::PairedDevices;
pub use probe::{ProbeRefusal, probe_allowed};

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
    /// For requests that carry a sign-in token: follows no redirects.
    direct_client: reqwest::Client,
    pool: sqlx::SqlitePool,
    chatgpt: RwLock<crate::chatgpt::ChatGptPlans>,
    providers: RwLock<HashMap<AccountId, Arc<dyn ModelProvider>>>,
    devices: RwLock<Option<Arc<dyn PairedDevices>>>,
}

impl Gateway {
    pub fn new(db: &Db, secrets: Arc<dyn SecretStore>, bus: EventBus) -> Self {
        let direct_client = crate::http::direct_client();
        let chatgpt = crate::chatgpt::ChatGptPlans::new(
            db.pool().clone(),
            secrets.clone(),
            direct_client.clone(),
            Default::default(),
        );
        Self {
            inner: Arc::new(Inner {
                accounts: AccountRepo::new(db.pool().clone()),
                models: ModelRepo::new(db.pool().clone()),
                usage: UsageRepo::new(db.pool().clone()),
                secrets,
                bus,
                client: crate::http::client(),
                direct_client,
                pool: db.pool().clone(),
                chatgpt: RwLock::new(chatgpt),
                providers: RwLock::new(HashMap::new()),
                devices: RwLock::new(None),
            }),
        }
    }

    pub fn usage(&self) -> &UsageRepo {
        &self.inner.usage
    }

    // ---- accounts -------------------------------------------------------

    pub async fn add_account(&self, new: NewAccount) -> Result<ProviderAccount, GatewayError> {
        let d = new.provider.descriptor();
        if !d.adapter_ready {
            return Err(GatewayError::Invalid(format!(
                "{} cannot be connected yet: {}",
                d.name, d.notes
            )));
        }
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
        self.check_plan_patch(&a, &patch).await?;
        Self::check_device_patch(&a, &patch)?;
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
        Self::check_device_removal(&a)?;
        self.end_plan_session(&a).await?;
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
