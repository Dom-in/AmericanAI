use super::*;
use crate::error::FailureClass;

fn request() -> ChatRequest {
    ChatRequest {
        model: "qwen3.5:4b".into(),
        system: Some("Be precise.".into()),
        messages: vec![
            Message::user("Read main.rs"),
            Message {
                role: Role::Assistant,
                content: vec![ContentPart::ToolCall {
                    id: "c1".into(),
                    name: "fs.read".into(),
                    arguments: json!({"path": "main.rs"}),
                }],
            },
            Message::tool_result("c1", "fn main() {}", false),
        ],
        tools: vec![ToolSpec {
            name: "fs.read".into(),
            description: "Read a file".into(),
            input_schema: json!({"type": "object"}),
        }],
        max_tokens: Some(1000),
        temperature: Some(0.2),
        ..Default::default()
    }
}

#[test]
fn sends_the_context_and_everything_v1_sent() {
    let body = encode(&request(), Some(16_384), false);
    assert_eq!(body["options"]["num_ctx"], 16_384);
    assert_eq!(body["options"]["num_predict"], 1000);
    assert_eq!(body["stream"], false);
    let m = body["messages"].as_array().unwrap();
    assert_eq!(m[0], json!({"role": "system", "content": "Be precise."}));
    // Arguments are an object on the native API, not a JSON string.
    assert_eq!(
        m[2]["tool_calls"][0]["function"]["arguments"],
        json!({"path": "main.rs"})
    );
    assert_eq!(m[3]["role"], "tool");
    assert_eq!(m[3]["tool_name"], "fs.read");
    assert_eq!(m[3]["tool_call_id"], "c1");
    assert_eq!(body["tools"][0]["function"]["name"], "fs.read");
    // Without a window, Ollama keeps its own setting.
    assert!(
        encode(&request(), None, true)["options"]
            .get("num_ctx")
            .is_none()
    );
}

#[test]
fn reads_text_tool_calls_and_usage_and_leaves_thinking_out() {
    let v = json!({
        "model": "qwen3.5:4b",
        "message": {"role": "assistant", "content": "", "thinking": "Let me look.",
            "tool_calls": [{"id": "call_x", "function": {"index": 0, "name": "fs.read", "arguments": {"path": "a.rs"}}}]},
        "done": true, "done_reason": "stop", "prompt_eval_count": 900, "eval_count": 12
    });
    let r = decode(&v, "m").unwrap();
    assert_eq!(r.stop_reason, StopReason::ToolUse);
    assert_eq!(r.usage.input_tokens, Some(900));
    assert_eq!(r.usage.output_tokens, Some(12));
    assert!(r.text().is_empty(), "thinking is not the answer");
    let calls: Vec<_> = r.tool_calls().collect();
    assert_eq!(calls.len(), 1);
    let v = json!({"message": {"role": "assistant", "content": "Done."}, "done": true, "done_reason": "length"});
    let r = decode(&v, "m").unwrap();
    assert_eq!(
        (r.text().as_str(), r.stop_reason),
        ("Done.", StopReason::MaxTokens)
    );
}

#[test]
fn errors_are_classified_like_on_v1() {
    let e = decode(
        &json!({"error": "XML syntax error on line 1: unexpected EOF"}),
        "m",
    )
    .unwrap_err();
    assert!(e.is_tool_call_unreadable(), "{e}");
    let mut lines = Lines::new("m".into());
    let out = lines.feed(r#"{"error":"does not support tools","status":400}"#);
    let e = out[0].as_ref().unwrap_err();
    assert!(e.is_no_tool_support(), "{e}");
    assert_eq!(e.class(), FailureClass::ModelIncompatible);
    assert!(lines.finished());
}

#[tokio::test]
async fn streams_lines_split_anywhere_into_one_answer() {
    let text = concat!(
        r#"{"message":{"role":"assistant","content":"Hé"},"done":false}"#,
        "\n",
        r#"{"message":{"role":"assistant","content":"llo","thinking":"x"},"done":false}"#,
        "\n",
        r#"{"message":{"role":"assistant","content":""},"done":true,"done_reason":"stop","prompt_eval_count":5,"eval_count":2}"#
    )
    .as_bytes();
    for cut in [1, 30, 31, 32, text.len() - 1] {
        let chunks: Vec<Result<Bytes, reqwest::Error>> = vec![
            Ok(Bytes::copy_from_slice(&text[..cut])),
            Ok(Bytes::copy_from_slice(&text[cut..])),
        ];
        let events: Vec<_> = drive(futures::stream::iter(chunks), Lines::new("m".into()))
            .collect()
            .await;
        let deltas: String = events
            .iter()
            .filter_map(|e| match e {
                Ok(StreamEvent::TextDelta { text }) => Some(text.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(deltas, "Héllo", "cut at {cut}");
        let Some(Ok(StreamEvent::Completed { response })) = events.last() else {
            panic!("no final answer at cut {cut}: {events:?}");
        };
        assert_eq!(response.text(), "Héllo");
        assert_eq!(response.stop_reason, StopReason::EndTurn);
    }
    // A stream that stops before `done` is a failure, not a short answer.
    let cut: Vec<Result<Bytes, reqwest::Error>> = vec![Ok(Bytes::from_static(
        b"{\"message\":{\"content\":\"Hi\"},\"done\":false}\n",
    ))];
    let events: Vec<_> = drive(futures::stream::iter(cut), Lines::new("m".into()))
        .collect()
        .await;
    assert!(events.last().unwrap().is_err());
}
