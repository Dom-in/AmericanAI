//! Generic JSON lines, for CLIs without a dedicated parser. Heuristics only:
//!
//! * `type` of `result`/`final` with a string `result`/`text`/`content`: final result;
//! * `type` of `tool_call`/`tool_use` with `name`/`tool_name`: tool call;
//! * any other object with a string `text`, `content` or `message`: assistant text;
//! * `usage` objects with `input_tokens`/`output_tokens`: usage;
//! * everything else is kept as unparsed.

use super::{AgentEvent, Usage, brief, cut, str_field};
use serde_json::Value;

fn text_of(v: &Value) -> Option<&str> {
    ["result", "text", "content", "message"]
        .iter()
        .find_map(|k| str_field(v, k))
}

pub(super) fn parse_line(v: &Value) -> Vec<AgentEvent> {
    let mut events = Vec::new();
    let kind = str_field(v, "type").unwrap_or("");
    match kind {
        "result" | "final" => {
            let is_error = v.get("is_error").and_then(Value::as_bool).unwrap_or(false);
            events.push(AgentEvent::FinalResult {
                text: cut(text_of(v).unwrap_or("")),
                is_error,
            });
        }
        "tool_call" | "tool_use" => {
            let name = str_field(v, "name")
                .or_else(|| str_field(v, "tool_name"))
                .unwrap_or("unknown");
            events.push(AgentEvent::ToolCall {
                name: cut(name),
                detail: brief(v.get("input").or_else(|| v.get("arguments"))),
            });
        }
        _ => {
            if let Some(text) = text_of(v) {
                events.push(AgentEvent::AssistantText { text: cut(text) });
            }
        }
    }
    if let Some(u) = v.get("usage") {
        let usage = Usage {
            input_tokens: u.get("input_tokens").and_then(Value::as_u64),
            output_tokens: u.get("output_tokens").and_then(Value::as_u64),
            cost_usd: u.get("cost_usd").and_then(Value::as_f64),
            ..Usage::default()
        };
        if usage != Usage::default() {
            events.push(AgentEvent::Usage(usage));
        }
    }
    events.extend(
        super::windows::codex(v, chrono::Utc::now())
            .into_iter()
            .map(AgentEvent::UsageWindow),
    );
    if events.is_empty() {
        events.push(AgentEvent::Unparsed {
            line: cut(&v.to_string()),
        });
    }
    events
}
