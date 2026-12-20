//! Gemini CLI `--output-format stream-json`: one event per line.
//!
//! * `{"type":"init","session_id":..,"model":..}`: ignored.
//! * `{"type":"message","role":"assistant","content":"..","delta":bool}`
//! * `{"type":"tool_use","tool_name":"write_file","tool_id":..,"parameters":{..}}`
//! * `{"type":"tool_result","tool_id":..,"status":..}`: ignored.
//! * `{"type":"error","severity":..,"message":..}`
//! * `{"type":"result","status":"success"|"error","stats":{"input_tokens":..,"output_tokens":..}}`
//!
//! The result event carries no text, so [`synthesise_final`] turns the
//! streamed assistant text into the final result.

use super::{AgentEvent, Usage, brief, cut, str_field};
use serde_json::Value;

/// Gemini CLI built-in tools that write files, with the parameter naming the file.
const WRITING_TOOLS: &[(&str, &str)] = &[("write_file", "file_path"), ("replace", "file_path")];

pub(super) fn parse_line(v: &Value) -> Vec<AgentEvent> {
    match str_field(v, "type") {
        Some("message") => {
            if str_field(v, "role") == Some("assistant")
                && let Some(text) = str_field(v, "content")
            {
                vec![AgentEvent::AssistantText { text: cut(text) }]
            } else {
                Vec::new()
            }
        }
        Some("tool_use") => {
            let name = str_field(v, "tool_name").unwrap_or("unknown");
            let params = v.get("parameters");
            let mut events = Vec::new();
            if let Some((_, field)) = WRITING_TOOLS.iter().find(|(t, _)| *t == name)
                && let Some(path) = params.and_then(|p| str_field(p, field))
            {
                events.push(AgentEvent::FileChanged { path: cut(path) });
            }
            events.push(AgentEvent::ToolCall {
                name: cut(name),
                detail: brief(params),
            });
            events
        }
        Some("error") => vec![AgentEvent::FinalResult {
            text: cut(str_field(v, "message").unwrap_or("error")),
            is_error: true,
        }],
        Some("result") => {
            let mut events = Vec::new();
            let stats = v.get("stats");
            let u = Usage {
                input_tokens: stats
                    .and_then(|s| s.get("input_tokens"))
                    .and_then(Value::as_u64),
                output_tokens: stats
                    .and_then(|s| s.get("output_tokens"))
                    .and_then(Value::as_u64),
                cost_usd: None,
                ..Usage::default()
            };
            if u != Usage::default() {
                events.push(AgentEvent::Usage(u));
            }
            if str_field(v, "status") == Some("error") {
                let msg = v
                    .get("error")
                    .and_then(|e| str_field(e, "message"))
                    .unwrap_or("the CLI reported an error");
                events.push(AgentEvent::FinalResult {
                    text: cut(msg),
                    is_error: true,
                });
            }
            events
        }
        Some("init" | "tool_result") => Vec::new(),
        _ => vec![AgentEvent::Unparsed {
            line: cut(&v.to_string()),
        }],
    }
}

/// Without an explicit final result, the joined assistant text becomes one.
pub(super) fn synthesise_final(events: &mut Vec<AgentEvent>) {
    if events
        .iter()
        .any(|e| matches!(e, AgentEvent::FinalResult { .. }))
    {
        return;
    }
    let text: String = events
        .iter()
        .filter_map(|e| match e {
            AgentEvent::AssistantText { text } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    if !text.is_empty() {
        events.push(AgentEvent::FinalResult {
            text: cut(&text),
            is_error: false,
        });
    }
}
