//! Shared fixtures for the router's integration tests: an in-memory database,
//! a real gateway, mock provider accounts and a manual clock.
#![allow(dead_code)]

use aai_core::id::AccountId;
use aai_core::{Event, EventBus, EventKind};
use aai_gateway::{
    Capabilities, ChatRequest, ContentPart, Gateway, InfoSource, MemorySecretStore, Message,
    MockProvider, ModelInfo, ModelProvider, NewAccount, Pricing, ProviderKind, Role, Support,
    ToolSpec,
};
use aai_router::{ManualClock, Router, RouterConfig, RoutingRequest};
use aai_storage::Db;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::broadcast::Receiver;

pub struct Env {
    pub db: Db,
    pub gateway: Gateway,
    pub bus: EventBus,
    pub router: Router,
    /// Drives both "now" and sleeping for the router.
    pub clock: ManualClock,
    pub events: Receiver<Event>,
}

/// Deterministic test configuration: no jitter, 100 ms base backoff.
pub fn test_config() -> RouterConfig {
    RouterConfig {
        jitter: 0.0,
        base_backoff: Duration::from_millis(100),
        max_backoff: Duration::from_secs(1),
        ..RouterConfig::default()
    }
}

pub async fn env() -> Env {
    env_with(test_config()).await
}

pub async fn env_with(config: RouterConfig) -> Env {
    let db = Db::open_in_memory().await.unwrap();
    let bus = EventBus::new(256);
    let events = bus.subscribe();
    let gateway = Gateway::new(&db, Arc::new(MemorySecretStore::default()), bus.clone());
    let clock = ManualClock::starting_now();
    let router = Router::new(&db, gateway.clone(), bus.clone())
        .with_config(config)
        .with_clock(Arc::new(clock.clone()))
        .with_sleeper(Arc::new(clock.clone()));
    Env {
        db,
        gateway,
        bus,
        router,
        clock,
        events,
    }
}

impl Env {
    /// Connect an account of `kind` backed by `provider`, and discover its models.
    pub async fn connect(
        &self,
        kind: ProviderKind,
        name: &str,
        priority: i64,
        provider: Arc<dyn ModelProvider>,
    ) -> AccountId {
        self.connect_limited(kind, name, priority, None, provider)
            .await
    }

    pub async fn connect_limited(
        &self,
        kind: ProviderKind,
        name: &str,
        priority: i64,
        monthly_limit_usd: Option<f64>,
        provider: Arc<dyn ModelProvider>,
    ) -> AccountId {
        let account = self
            .gateway
            .add_account(NewAccount {
                provider: kind,
                display_name: name.to_string(),
                // Never contacted: the provider is replaced by a mock below.
                base_url: (kind != ProviderKind::Mock).then(|| "http://127.0.0.1:9/v1".to_string()),
                api_key: None,
                account_group: None,
                priority: Some(priority),
                monthly_limit_usd,
            })
            .await
            .unwrap();
        self.gateway.install_provider(account.id, provider);
        self.gateway.discover_models(account.id).await.unwrap();
        account.id
    }

    /// A local mock account offering one fully capable, free model.
    pub async fn mock(&self, name: &str, priority: i64, model: &str) -> (AccountId, MockProvider) {
        let provider = MockProvider::new(&[model]);
        let id = self
            .connect(
                ProviderKind::Mock,
                name,
                priority,
                Arc::new(provider.clone()),
            )
            .await;
        (id, provider)
    }

    /// `ModelFallback` events published so far.
    pub fn fallbacks(&mut self) -> Vec<Event> {
        let mut out = Vec::new();
        while let Ok(event) = self.events.try_recv() {
            if event.kind == EventKind::ModelFallback {
                out.push(event);
            }
        }
        out
    }
}

/// A model description with explicit capabilities, window and price.
pub fn model_info(
    id: &str,
    window: Option<u32>,
    pricing: Option<(f64, f64)>,
    vision: Support,
) -> ModelInfo {
    let mut info = ModelInfo::basic(id);
    info.context_window = window;
    info.capabilities = Capabilities {
        streaming: Support::Yes,
        tools: Support::Yes,
        vision,
        structured_output: Support::Yes,
        ..Default::default()
    };
    info.pricing = pricing.map(|(input, output)| Pricing {
        input_per_mtok: input,
        output_per_mtok: output,
        source: InfoSource::Provider,
    });
    info
}

/// A realistic multi-turn conversation with a system prompt and a tool round trip.
pub fn conversation() -> ChatRequest {
    ChatRequest {
        model: String::new(),
        system: Some("You are a careful Rust engineer.".into()),
        messages: vec![
            Message::user("Fix the failing test in parser.rs."),
            Message {
                role: Role::Assistant,
                content: vec![
                    ContentPart::Text {
                        text: "Let me read the file.".into(),
                    },
                    ContentPart::ToolCall {
                        id: "call-1".into(),
                        name: "read_file".into(),
                        arguments: serde_json::json!({"path": "parser.rs"}),
                    },
                ],
            },
            Message::tool_result("call-1", "fn parse() { todo!() }", false),
            Message::assistant("The function is unimplemented."),
            Message::user("Implement it."),
        ],
        tools: vec![ToolSpec {
            name: "read_file".into(),
            description: "Read a file".into(),
            input_schema: serde_json::json!({"type": "object"}),
        }],
        max_tokens: Some(256),
        temperature: Some(0.2),
        json_schema: None,
        cache_breakpoints: Vec::new(),
        effort: None,
    }
}

pub fn simple(text: &str) -> ChatRequest {
    ChatRequest {
        messages: vec![Message::user(text)],
        ..Default::default()
    }
}

pub fn request(chat: ChatRequest) -> RoutingRequest {
    RoutingRequest::new(chat, "rust_development")
}

/// A long conversation: instructions, `turns` filler messages of ~100 tokens, a final question.
pub fn long_conversation(turns: usize) -> ChatRequest {
    let mut messages = vec![Message::user("INSTRUCTIONS: keep every invariant.")];
    for i in 0..turns {
        let body = format!("turn-{i} {}", "x".repeat(400));
        messages.push(if i % 2 == 0 {
            Message::assistant(body)
        } else {
            Message::user(body)
        });
    }
    messages.push(Message::user("FINAL QUESTION"));
    ChatRequest {
        system: Some("SYSTEM PROMPT".into()),
        messages,
        max_tokens: Some(200),
        ..Default::default()
    }
}
