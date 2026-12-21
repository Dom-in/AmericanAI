//! Unit tests for candidate selection. Everything is built in memory: no
//! database, no gateway, no clock.

use super::*;
use crate::request::Capability;
use crate::request::{Complexity, ModelPreferences, Objective};
use crate::scoring;
use aai_gateway::{
    AccountHealth, AuthMethod, Capabilities, ChatRequest, ContentPart, InfoSource, Message,
    ModelInfo, ModelOverrides, Role,
};
use aai_gateway::{HealthStatus, ProviderKind};
use chrono::Duration;
use chrono::Utc;

fn account(provider: ProviderKind, name: &str) -> ProviderAccount {
    let now = aai_core::now();
    ProviderAccount {
        id: AccountId::new(),
        provider,
        display_name: name.to_string(),
        auth_method: AuthMethod::None,
        base_url: None,
        has_secret: false,
        account_group: None,
        priority: 100,
        enabled: true,
        monthly_limit_usd: None,
        default_model: None,
        health: AccountHealth {
            status: HealthStatus::Healthy,
            ..Default::default()
        },
        created_at: now,
        updated_at: now,
    }
}

fn model(account: &ProviderAccount, id: &str) -> RegisteredModel {
    RegisteredModel {
        account_id: account.id,
        info: ModelInfo::basic(id),
        overrides: ModelOverrides::default(),
        available: true,
        discovered_at: aai_core::now(),
        last_verified_at: None,
    }
}

fn priced(mut m: RegisteredModel, input: f64, output: f64) -> RegisteredModel {
    m.info.pricing = Some(Pricing {
        input_per_mtok: input,
        output_per_mtok: output,
        source: InfoSource::Provider,
    });
    m
}

fn tiered(mut m: RegisteredModel, tier: u8) -> RegisteredModel {
    m.overrides.tier = Some(tier);
    m
}

fn with_vision(mut m: RegisteredModel, vision: Support) -> RegisteredModel {
    m.info.capabilities = Capabilities {
        vision,
        ..Default::default()
    };
    m
}

fn with_window(mut m: RegisteredModel, window: u32) -> RegisteredModel {
    m.info.context_window = Some(window);
    m
}

fn snapshot(accounts: Vec<ProviderAccount>, models: Vec<RegisteredModel>) -> Snapshot {
    Snapshot {
        accounts,
        models,
        stats: vec![],
        month_spend_usd: HashMap::new(),
        now: aai_core::now(),
    }
}

fn text_request() -> RoutingRequest {
    RoutingRequest::new(
        ChatRequest {
            messages: vec![Message::user("summarise the report")],
            ..Default::default()
        },
        "research",
    )
}

fn vision_request() -> RoutingRequest {
    let image = Message {
        role: Role::User,
        content: vec![ContentPart::Image {
            media_type: "image/png".into(),
            data: "AAAA".into(),
        }],
    };
    RoutingRequest::new(
        ChatRequest {
            messages: vec![Message::user("what is this?"), image],
            ..Default::default()
        },
        "vision_qa",
    )
}

fn stats_row(
    m: &RegisteredModel,
    kind: &str,
    requests: u64,
    successes: u64,
    avg_latency_ms: u64,
) -> ModelStats {
    ModelStats {
        account_id: m.account_id,
        model_id: m.info.model_id.clone(),
        task_kind: kind.to_string(),
        requests,
        successes,
        total_latency_ms: successes * avg_latency_ms,
        input_tokens: 0,
        output_tokens: 0,
        known_cost_usd: 0.0,
        verified_passes: 0,
        verified_failures: 0,
        updated_at: aai_core::now(),
    }
}

fn select(req: &RoutingRequest, snap: &Snapshot) -> Selection {
    select_candidates(req, false, snap, &SelectionConfig::default())
}

fn ids(sel: &Selection) -> Vec<&str> {
    sel.candidates.iter().map(|c| c.model_id.as_str()).collect()
}

fn reason_of<'a>(sel: &'a Selection, model_id: &str) -> &'a ExclusionReason {
    &sel.exclusions
        .iter()
        .find(|e| e.model_id == model_id)
        .unwrap_or_else(|| panic!("{model_id} was not excluded"))
        .reason
}

mod chatgpt_plan;
mod context_window;
mod filters;
mod no_route;
mod practice;
mod ranking;
