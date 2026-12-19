use super::*;
use aai_gateway::{ContentPart, Message, Role, ToolSpec};

fn chat(text: &str) -> ChatRequest {
    ChatRequest {
        messages: vec![Message::user(text)],
        ..Default::default()
    }
}

#[test]
fn requirements_are_derived_from_the_request() {
    let mut c = chat("describe this");
    c.messages.push(Message {
        role: Role::User,
        content: vec![ContentPart::Image {
            media_type: "image/png".into(),
            data: "AAAA".into(),
        }],
    });
    c.tools.push(ToolSpec {
        name: "t".into(),
        description: "d".into(),
        input_schema: serde_json::json!({}),
    });
    c.json_schema = Some(serde_json::json!({"type": "object"}));
    c.max_tokens = Some(500);
    let req = RoutingRequest::new(c, "x").require(Capability::Reasoning);
    let r = req.requirements(false);
    assert_eq!(
        r.capabilities,
        vec![
            Capability::Tools,
            Capability::Vision,
            Capability::StructuredOutput,
            Capability::Reasoning
        ]
    );
    assert_eq!(r.reserved_output_tokens, 500);
    assert_eq!(r.min_context_tokens, req.chat.estimate_tokens() + 500);
    assert!(
        req.requirements(true)
            .capabilities
            .contains(&Capability::Streaming)
    );
}

#[test]
fn plain_text_has_no_capability_requirements_and_default_reserve() {
    let req = RoutingRequest::new(chat("hello"), "x");
    let r = req.requirements(false);
    assert!(r.capabilities.is_empty());
    assert_eq!(r.reserved_output_tokens, DEFAULT_RESERVED_OUTPUT_TOKENS);
}

#[test]
fn explicit_min_context_raises_but_never_lowers_the_requirement() {
    let mut req = RoutingRequest::new(chat("hello"), "x");
    let derived = req.requirements(false).min_context_tokens;
    req.min_context_tokens = Some(1);
    assert_eq!(req.requirements(false).min_context_tokens, derived);
    req.min_context_tokens = Some(100_000);
    assert_eq!(req.requirements(false).min_context_tokens, 100_000);
}

#[test]
fn task_kind_is_normalised() {
    assert_eq!(
        normalize_task_kind("  Rust_Development "),
        "rust_development"
    );
    assert_eq!(normalize_task_kind("   "), DEFAULT_TASK_KIND);
}

#[test]
fn merging_preferences_keeps_every_restriction() {
    let a1 = AccountId::new();
    let base = ModelPreferences {
        local_only: true,
        max_cost_per_request_usd: Some(1.0),
        excluded_accounts: vec![a1],
        preferred_models: vec!["base".into()],
        pinned_model: Some("base-pin".into()),
        max_tier: Some(4),
        ..Default::default()
    };
    let over = ModelPreferences {
        max_cost_per_request_usd: Some(0.25),
        preferred_models: vec!["mine".into(), "base".into()],
        pinned_model: Some("my-pin".into()),
        ..Default::default()
    };
    let m = base.merged_with(&over);
    assert!(m.local_only);
    assert_eq!(m.max_cost_per_request_usd, Some(0.25));
    assert_eq!(m.excluded_accounts, vec![a1]);
    assert_eq!(
        m.preferred_models,
        vec!["mine".to_string(), "base".to_string()]
    );
    assert_eq!(m.pinned_model.as_deref(), Some("my-pin"));
    assert_eq!(m.max_tier, Some(4));
}

#[test]
fn deserialising_a_minimal_request_allows_context_fitting() {
    let req: RoutingRequest = serde_json::from_value(serde_json::json!({
        "chat": {"model": "", "system": null, "messages": [], "max_tokens": null, "temperature": null, "json_schema": null}
    }))
    .unwrap();
    assert!(req.allow_context_fitting);
}
