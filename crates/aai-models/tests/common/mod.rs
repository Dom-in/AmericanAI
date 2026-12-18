//! Shared test setup: an in-memory database, accounts and a settable clock.
#![allow(dead_code)]

use aai_core::id::AccountId;
use aai_gateway::{Capabilities, InfoSource, ModelInfo, Pricing, ProviderKind, Support};
use aai_models::{CatalogStore, Scope};
use aai_storage::Db;
use chrono::{DateTime, Duration, TimeZone, Utc};
use std::sync::{Arc, Mutex};

pub struct Env {
    pub db: Db,
    pub store: CatalogStore,
    pub clock: Arc<Mutex<DateTime<Utc>>>,
}

pub fn t0() -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 12, 1, 9, 0, 0).unwrap()
}

impl Env {
    pub async fn new() -> Self {
        let db = Db::open_in_memory().await.unwrap();
        let clock = Arc::new(Mutex::new(t0()));
        let c = clock.clone();
        let store =
            CatalogStore::new(db.pool().clone()).with_clock(Arc::new(move || *c.lock().unwrap()));
        Self { db, store, clock }
    }

    pub fn advance(&self, d: Duration) {
        let mut t = self.clock.lock().unwrap();
        *t += d;
    }

    pub fn now(&self) -> DateTime<Utc> {
        *self.clock.lock().unwrap()
    }

    /// Insert a provider account row (the gateway's table) and return its scope.
    pub async fn account(&self, provider: ProviderKind) -> Scope {
        let id = AccountId::new();
        let kind = serde_json::to_value(provider).unwrap();
        sqlx::query(
            "INSERT INTO provider_accounts (id, provider, display_name, auth_method, created_at, updated_at)
             VALUES (?, ?, 'Test account', 'api_key', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
        )
        .bind(id.to_string())
        .bind(kind.as_str().unwrap().to_string())
        .execute(self.db.pool())
        .await
        .unwrap();
        Scope::account(id, provider)
    }
}

pub fn model(id: &str) -> ModelInfo {
    ModelInfo::basic(id)
}

pub fn priced(id: &str, input: f64, output: f64) -> ModelInfo {
    let mut m = ModelInfo::basic(id);
    m.pricing = Some(Pricing {
        input_per_mtok: input,
        output_per_mtok: output,
        source: InfoSource::Provider,
    });
    m
}

pub fn rich(id: &str, ctx: u32) -> ModelInfo {
    let mut m = ModelInfo::basic(id);
    m.display_name = format!("{id} (display)");
    m.context_window = Some(ctx);
    m.max_output_tokens = Some(ctx / 4);
    m.capabilities = Capabilities {
        streaming: Support::Yes,
        tools: Support::Yes,
        vision: Support::No,
        ..Default::default()
    };
    m
}
