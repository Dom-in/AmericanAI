//! Claude Code `claude -p --output-format stream-json --verbose`: one JSON
//! message per line.
//!
//! * `{"type":"system","subtype":"init",...}`: ignored.
//! * `{"type":"system","subtype":"api_retry","error":"rate_limit"|"billing_error"|
//!   "authentication_failed",...,"resets_at":..}`: a limit (see [`limit_in`]).
//! * `{"type":"rate_limit_event","rate_limit_info":{...}}`: a usage window
//!   (see [`super::windows`]); `"status":"rejected"` with `resetsAt` is also a limit.
//! * `{"type":"assistant","message":{"content":[...],"usage":{...}}}`:
//!   `text` blocks and `tool_use` blocks.
//! * `{"type":"user",...}`: tool results fed back to the model; ignored.
//! * `{"type":"result","subtype":"success"|"error_*","is_error":bool,
//!   "result":"...","total_cost_usd":n,"usage":{...}}`: the final result.

use super::{AgentEvent, LimitNotice, Usage, brief, cut, str_field};
use serde_json::Value;

/// Built-in Claude Code tools that write files, with the input field naming the file.
const WRITING_TOOLS: &[(&str, &str)] = &[
    ("Write", "file_path"),
    ("Edit", "file_path"),
    ("MultiEdit", "file_path"),
    ("NotebookEdit", "notebook_path"),
];

pub(super) fn parse_line(v: &Value) -> Vec<AgentEvent> {
    match str_field(v, "type") {
        Some("assistant") => assistant(v),
        Some("result") => result(v),
        Some("system") => limit_in(v)
            .map(|notice| vec![AgentEvent::Limit(notice)])
            .unwrap_or_default(),
        Some("rate_limit_event") => {
            let mut events: Vec<AgentEvent> = rejected_limit(v)
                .map(AgentEvent::Limit)
                .into_iter()
                .collect();
            events.extend(super::windows::claude(v).map(AgentEvent::UsageWindow));
            events
        }
        Some("user" | "stream_event") => Vec::new(),
        _ => vec![AgentEvent::Unparsed {
            line: cut(&v.to_string()),
        }],
    }
}

fn assistant(v: &Value) -> Vec<AgentEvent> {
    let mut events = Vec::new();
    let Some(message) = v.get("message") else {
        return events;
    };
    if let Some(blocks) = message.get("content").and_then(Value::as_array) {
        for block in blocks {
            match str_field(block, "type") {
                Some("text") => {
                    if let Some(text) = str_field(block, "text") {
                        events.push(AgentEvent::AssistantText { text: cut(text) });
                    }
                }
                Some("tool_use") => {
                    let name = str_field(block, "name").unwrap_or("unknown").to_string();
                    let input = block.get("input");
                    if let Some((_, field)) = WRITING_TOOLS.iter().find(|(t, _)| *t == name)
                        && let Some(path) = input.and_then(|i| str_field(i, field))
                    {
                        events.push(AgentEvent::FileChanged { path: cut(path) });
                    }
                    events.push(AgentEvent::ToolCall {
                        name: cut(&name),
                        detail: brief(input),
                    });
                }
                _ => {}
            }
        }
    }
    events
}

fn result(v: &Value) -> Vec<AgentEvent> {
    let is_error = v.get("is_error").and_then(Value::as_bool).unwrap_or(false)
        || str_field(v, "subtype").is_some_and(|s| s.starts_with("error"));
    let text = str_field(v, "result")
        .map(str::to_string)
        .unwrap_or_else(|| str_field(v, "subtype").unwrap_or("").to_string());
    let mut events = vec![AgentEvent::FinalResult {
        text: cut(&text),
        is_error,
    }];
    let usage = v.get("usage");
    let u = Usage {
        input_tokens: usage
            .and_then(|u| u.get("input_tokens"))
            .and_then(Value::as_u64),
        output_tokens: usage
            .and_then(|u| u.get("output_tokens"))
            .and_then(Value::as_u64),
        cost_usd: v.get("total_cost_usd").and_then(Value::as_f64),
        cache_read_tokens: usage
            .and_then(|u| u.get("cache_read_input_tokens"))
            .and_then(Value::as_u64),
        cache_write_tokens: usage
            .and_then(|u| u.get("cache_creation_input_tokens"))
            .and_then(Value::as_u64),
        model: only_model(v),
    };
    if u != Usage::default() {
        events.push(AgentEvent::Usage(u));
    }
    events
}

/// The model named in `modelUsage` when exactly one is.
fn only_model(v: &Value) -> Option<String> {
    let models = v.get("modelUsage")?.as_object()?;
    match models.keys().collect::<Vec<_>>().as_slice() {
        [one] => Some(cut(one)),
        _ => None,
    }
}

/// Error categories after which the run stops and hands over instead of
/// letting the CLI keep retrying: a usage limit (with its reset time), a
/// billing problem, or a login that no longer works.
const STOP_CATEGORIES: &[&str] = &["rate_limit", "billing_error", "authentication_failed"];

/// A `rate_limit_event` saying the limit is reached, with its reset time.
pub(super) fn rejected_limit(v: &Value) -> Option<LimitNotice> {
    let w = super::windows::claude(v)?;
    if !w.limited {
        return None;
    }
    Some(LimitNotice {
        category: "rate_limit".into(),
        resets_at: Some(w.resets_at?.to_rfc3339()),
    })
}

/// A limit reported by an `api_retry` system message. A `rate_limit`
/// counts only when it carries `resets_at` (a usage limit, not a blip).
pub(super) fn limit_in(v: &Value) -> Option<LimitNotice> {
    if str_field(v, "subtype") != Some("api_retry") {
        return None;
    }
    let category =
        str_field(v, "error").or_else(|| v.get("error").and_then(|e| str_field(e, "type")))?;
    if !STOP_CATEGORIES.contains(&category) {
        return None;
    }
    let resets_at = v.get("resets_at").and_then(|r| match r {
        Value::String(s) => Some(cut(s)),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    });
    if category == "rate_limit" && resets_at.is_none() {
        return None;
    }
    Some(LimitNotice {
        category: category.to_string(),
        resets_at,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn usage_of(events: Vec<AgentEvent>) -> Option<Usage> {
        events.into_iter().find_map(|e| match e {
            AgentEvent::Usage(u) => Some(u),
            _ => None,
        })
    }

    #[test]
    fn result_reports_cache_tokens_and_the_single_model() {
        let line = json!({
            "type": "result", "subtype": "success", "is_error": false, "result": "done",
            "usage": {"input_tokens": 10, "output_tokens": 20,
                      "cache_read_input_tokens": 300, "cache_creation_input_tokens": 40},
            "modelUsage": {"claude-sonnet-4-5": {"inputTokens": 10}}
        });
        let u = usage_of(parse_line(&line)).unwrap();
        assert_eq!((u.input_tokens, u.output_tokens), (Some(10), Some(20)));
        assert_eq!(
            (u.cache_read_tokens, u.cache_write_tokens),
            (Some(300), Some(40))
        );
        assert_eq!(u.model.as_deref(), Some("claude-sonnet-4-5"));
    }

    #[test]
    fn several_models_or_no_cache_fields_stay_unknown() {
        let line = json!({
            "type": "result", "subtype": "success", "result": "done",
            "usage": {"input_tokens": 1, "output_tokens": 2},
            "modelUsage": {"a": {}, "b": {}}
        });
        let u = usage_of(parse_line(&line)).unwrap();
        assert_eq!(u.model, None);
        assert_eq!((u.cache_read_tokens, u.cache_write_tokens), (None, None));
    }
}
