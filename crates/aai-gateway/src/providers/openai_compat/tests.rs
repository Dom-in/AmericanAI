//! Encoding, decoding and feature checks.
use super::*;

fn p() -> OpenAiCompatProvider {
    OpenAiCompatProvider::new(reqwest::Client::new(), "http://x/v1/", None)
}

#[test]
fn encodes_tool_round_trip() {
    let req = ChatRequest {
        model: "m".into(),
        system: Some("sys".into()),
        messages: vec![
            Message::user("hi"),
            Message {
                role: Role::Assistant,
                content: vec![ContentPart::ToolCall {
                    id: "c1".into(),
                    name: "f".into(),
                    arguments: json!({"a": 1}),
                }],
            },
            Message::tool_result("c1", "ok", false),
        ],
        tools: vec![ToolSpec {
            name: "f".into(),
            description: "d".into(),
            input_schema: json!({"type": "object"}),
        }],
        max_tokens: Some(100),
        ..Default::default()
    };
    let b = p().encode(&req, false);
    assert_eq!(b["messages"][0]["role"], "system");
    assert_eq!(
        b["messages"][2]["tool_calls"][0]["function"]["arguments"],
        "{\"a\":1}"
    );
    assert!(b["messages"][2]["content"].is_null());
    assert_eq!(b["messages"][3]["role"], "tool");
    assert_eq!(b["messages"][3]["tool_call_id"], "c1");
    assert_eq!(b["tools"][0]["function"]["name"], "f");
    assert_eq!(b["max_tokens"], 100);
    assert!(
        p().with_max_completion_tokens(true).encode(&req, false)["max_completion_tokens"]
            .is_number()
    );
}

#[test]
fn decodes_tool_calls_and_usage() {
    let v = json!({
        "model": "gpt-x",
        "choices": [{"finish_reason": "tool_calls", "message": {"content": null,
          "tool_calls": [{"id": "c", "function": {"name": "f", "arguments": "{\"q\":\"x\"}"}}]}}],
        "usage": {"prompt_tokens": 10, "completion_tokens": 5}
    });
    let r = OpenAiCompatProvider::decode(&v, "m").unwrap();
    assert_eq!(r.stop_reason, StopReason::ToolUse);
    assert_eq!(r.tool_calls().next().unwrap().2["q"], "x");
    assert_eq!(r.usage.input_tokens, Some(10));
}

#[test]
fn text_only_servers_refuse_tools_images_and_schemas() {
    let gpt4all = p().features(crate::ProviderKind::Gpt4All.descriptor().chat);
    let mut req = ChatRequest {
        model: "m".into(),
        messages: vec![Message::user("hi")],
        ..Default::default()
    };
    assert!(gpt4all.check_features(&req).is_ok());
    req.json_schema = Some(json!({"type": "object"}));
    let e = gpt4all.check_features(&req).unwrap_err();
    assert_eq!(e.class(), crate::FailureClass::ModelIncompatible);
    assert!(p().check_features(&req).is_ok());
}
