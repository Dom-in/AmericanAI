//! Claude Code `claude -p --output-format stream-json --verbose`: one JSON
//! message per line.
//!
//! * `{"type":"system","subtype":"init",...}`: ignored.
//! * `{"type":"system","subtype":"api_retry","error":"rate_limit"|"billing_error"|
//!   "authentication_failed",...,"resets_at":..}`: a limit (see [`limit_in`]).
//! * `{"type":"rate_limit_event","rate_limit_info":{...}}`: a usage window
//!   (see [`super::windows`]); `"status":"rejected"` with `resetsAt` is also a limit.
//! * `{"type":"system","subtype":"permission_denied","tool_name":..,"tool_use_id":..}`:
//!   a denied call, as it happens (the docs call it best-effort).
//! * `{"type":"assistant","message":{"content":[...],"usage":{...}}}`:
//!   `text` blocks and `tool_use` blocks.
//! * `{"type":"user",...}`: tool results fed back to the model; ignored.
//! * `{"type":"result","subtype":"success"|"error_*","is_error":bool,
//!   "result":"...","total_cost_usd":n,"usage":{...},"permission_denials":
//!   [{"tool_name":..,"tool_use_id":..,"tool_input":{..}}]}`: the final result,
//!   with the authoritative list of denied calls.

use super::{
    AgentEvent, LimitNotice, MAX_MODELS, ModelTokens, Usage, brief, cut, merge_models, model_name,
    sane_estimate, str_field,
};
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
        Some("system") if str_field(v, "subtype") == Some("permission_denied") => {
            denied(v).into_iter().collect()
        }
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

/// A file-writing tool, by name.
pub(crate) fn writes_files(tool: &str) -> bool {
    WRITING_TOOLS.iter().any(|(t, _)| *t == tool)
}

fn denied(v: &Value) -> Option<AgentEvent> {
    let input = v.get("tool_input");
    let target = ["file_path", "notebook_path", "path", "command", "url"]
        .iter()
        .find_map(|f| input.and_then(|i| str_field(i, f)));
    Some(AgentEvent::Denied {
        call: cut(str_field(v, "tool_use_id").unwrap_or_default()),
        name: cut(str_field(v, "tool_name")?),
        target: target.map(cut),
    })
}

fn result(v: &Value) -> Vec<AgentEvent> {
    let is_error = v.get("is_error").and_then(Value::as_bool).unwrap_or(false)
        || str_field(v, "subtype").is_some_and(|s| s.starts_with("error"));
    let text = str_field(v, "result")
        .map(str::to_string)
        .unwrap_or_else(|| str_field(v, "subtype").unwrap_or("").to_string());
    let mut events: Vec<AgentEvent> = v
        .get("permission_denials")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(denied)
        .collect();
    events.push(AgentEvent::FinalResult {
        text: cut(&text),
        is_error,
    });
    let u = model_usage(v).unwrap_or_else(|| main_loop_usage(v));
    if u != Usage::default() {
        events.push(AgentEvent::Usage(u));
    }
    events
}

/// The run's tokens from `modelUsage`: subagents included, and a running
/// total over the run's results. `None` unless every model has its counts.
/// <https://code.claude.com/docs/en/agent-sdk/cost-tracking>
fn model_usage(v: &Value) -> Option<Usage> {
    let models = v
        .get("modelUsage")?
        .as_object()
        .filter(|m| !m.is_empty() && m.len() <= MAX_MODELS)?;
    let sum = |key: &str| {
        models
            .values()
            .map(|m| m.get(key).and_then(Value::as_u64))
            .try_fold(0u64, |n, m| m.map(|m| n.saturating_add(m)))
    };
    Some(Usage {
        input_tokens: Some(sum("inputTokens")?),
        output_tokens: Some(sum("outputTokens")?),
        cost_usd: own_estimate(v),
        cache_read_tokens: sum("cacheReadInputTokens"),
        cache_write_tokens: sum("cacheCreationInputTokens"),
        model: only_model(v),
        running_total: true,
        cost_running_total: true,
        cost_unknown: unpriced(v),
        models: merge_models(
            models
                .iter()
                .map(|(name, m)| {
                    let n = |key: &str| m.get(key).and_then(Value::as_u64);
                    ModelTokens {
                        model: model_name(name),
                        input_tokens: n("inputTokens"),
                        output_tokens: n("outputTokens"),
                        cache_read_tokens: n("cacheReadInputTokens"),
                        cache_write_tokens: n("cacheCreationInputTokens"),
                    }
                })
                .collect(),
        ),
    })
}

/// Claude Code's own estimate of the run so far. Nothing when it gives
/// none, when it is zeroed (as after a crash), or when Claude Code says it
/// knew no price for one of the models: the figure would leave that out.
fn own_estimate(v: &Value) -> Option<f64> {
    v.get("total_cost_usd")
        .and_then(Value::as_f64)
        .filter(|usd| !unpriced(v) && *usd != 0.0)
        .and_then(sane_estimate)
}

/// Claude Code says it knew no price for one of the models.
fn unpriced(v: &Value) -> bool {
    v.get("modelUsage")
        .and_then(Value::as_object)
        .is_some_and(|m| {
            m.values()
                .any(|u| str_field(u, "costBasis") == Some("unknown"))
        })
}

/// Without per-model counts: `usage`, which leaves subagents out.
fn main_loop_usage(v: &Value) -> Usage {
    let usage = v.get("usage");
    Usage {
        input_tokens: usage
            .and_then(|u| u.get("input_tokens"))
            .and_then(Value::as_u64),
        output_tokens: usage
            .and_then(|u| u.get("output_tokens"))
            .and_then(Value::as_u64),
        cost_usd: own_estimate(v),
        cache_read_tokens: usage
            .and_then(|u| u.get("cache_read_input_tokens"))
            .and_then(Value::as_u64),
        cache_write_tokens: usage
            .and_then(|u| u.get("cache_creation_input_tokens"))
            .and_then(Value::as_u64),
        model: only_model(v),
        running_total: false,
        cost_running_total: true,
        cost_unknown: unpriced(v),
        models: Vec::new(),
    }
}

/// The model named in `modelUsage` when exactly one is.
fn only_model(v: &Value) -> Option<String> {
    let models = v.get("modelUsage")?.as_object()?;
    match models.keys().collect::<Vec<_>>().as_slice() {
        [one] => Some(model_name(one)),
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

    #[test]
    fn subagents_count_and_a_later_result_replaces_the_running_total() {
        let line = |input: u64, usage_input: u64| {
            json!({
                "type": "result", "subtype": "success", "result": "done",
                "usage": {"input_tokens": usage_input, "output_tokens": usage_input},
                "modelUsage": {"m": {"inputTokens": input, "outputTokens": 5,
                    "cacheReadInputTokens": 7, "cacheCreationInputTokens": 0}}
            })
        };
        // The main loop alone used 10; with its subagents the run used 90.
        let mut events = parse_line(&line(40, 10));
        events.extend(parse_line(&line(90, 10)));
        // A crash can end with a zeroed result.
        events.extend(parse_line(&json!({
            "type": "result", "subtype": "error_during_execution",
            "usage": {"input_tokens": 0, "output_tokens": 0},
            "modelUsage": {"m": {"inputTokens": 0, "outputTokens": 0}}
        })));
        let u = super::super::total_usage(&events).unwrap();
        assert_eq!((u.input_tokens, u.output_tokens), (Some(90), Some(5)));
        assert_eq!(
            (u.cache_read_tokens, u.cache_write_tokens),
            (Some(7), Some(0))
        );
        assert_eq!(u.model.as_deref(), Some("m"));
    }

    #[test]
    fn several_models_add_up_but_name_no_single_model() {
        let u = usage_of(parse_line(&json!({
            "type": "result", "subtype": "success", "result": "done",
            "usage": {"input_tokens": 1, "output_tokens": 1},
            "modelUsage": {"a": {"inputTokens": 10, "outputTokens": 1},
                           "b": {"inputTokens": 20, "outputTokens": 2}}
        })))
        .unwrap();
        assert_eq!((u.input_tokens, u.output_tokens), (Some(30), Some(3)));
        assert_eq!(u.model, None);
    }

    #[test]
    fn the_own_estimate_is_the_last_given_one_and_never_a_partial_one() {
        let result = |cost: Value, basis: &str| {
            json!({
                "type": "result", "subtype": "success", "result": "done", "total_cost_usd": cost,
                "modelUsage": {"a": {"inputTokens": 10, "outputTokens": 1, "costBasis": "list"},
                               "b": {"inputTokens": 20, "outputTokens": 2, "costBasis": basis,
                                     "cacheCreationInputTokens": 4}}
            })
        };
        let total = |lines: &[Value]| {
            let events: Vec<_> = lines.iter().flat_map(parse_line).collect();
            super::super::total_usage(&events).unwrap()
        };
        let u = total(&[result(json!(0.1), "list"), result(json!(0.25), "list")]);
        assert_eq!(u.cost_usd, Some(0.25), "a running total is not added up");
        assert_eq!(u.models.len(), 2);
        assert_eq!(
            (u.models[1].model.as_str(), u.models[1].cache_write_tokens),
            ("b", Some(4))
        );
        assert_eq!(u.models[0].cache_write_tokens, None, "not reported");
        for none in [
            result(json!(0.25), "unknown"),
            result(json!(0), "list"),
            result(Value::Null, "list"),
        ] {
            assert_eq!(total(&[none]).cost_usd, None);
        }
        // Without per-model counts the estimate is still a running total.
        let old = |cost: f64| {
            json!({"type": "result", "result": "", "total_cost_usd": cost,
                   "usage": {"input_tokens": 1, "output_tokens": 1}})
        };
        assert_eq!(total(&[old(0.1), old(0.3)]).cost_usd, Some(0.3));
    }

    #[test]
    fn a_later_unknown_price_leaves_the_run_without_a_figure() {
        let result = |cost: f64, basis: &str| {
            json!({
                "type": "result", "subtype": "success", "result": "done", "total_cost_usd": cost,
                "modelUsage": {"a": {"inputTokens": 10, "outputTokens": 1, "costBasis": basis}}
            })
        };
        let total = |lines: &[Value]| {
            let events: Vec<_> = lines.iter().flat_map(parse_line).collect();
            super::super::total_usage(&events).unwrap().cost_usd
        };
        assert_eq!(
            total(&[result(0.5, "list"), result(0.9, "unknown")]),
            None,
            "not the earlier, lower figure"
        );
        // A later complete figure counts again.
        let back = total(&[
            result(0.5, "list"),
            result(0.9, "unknown"),
            result(1.2, "list"),
        ]);
        assert_eq!(back, Some(1.2));
        // The same without per-model counts.
        let old = |cost: f64, basis: &str| {
            json!({"type": "result", "result": "", "total_cost_usd": cost,
                   "usage": {"input_tokens": 1, "output_tokens": 1},
                   "modelUsage": {"a": {"costBasis": basis}}})
        };
        assert_eq!(total(&[old(0.5, "list"), old(0.9, "unknown")]), None);
    }

    #[test]
    fn absurd_costs_are_dropped_and_long_names_cut_and_merged() {
        let result = |cost: f64| {
            json!({"type": "result", "result": "", "total_cost_usd": cost,
                   "modelUsage": {"a": {"inputTokens": 1, "outputTokens": 1, "costBasis": "list"}}})
        };
        let total = |lines: &[Value]| {
            let events: Vec<_> = lines.iter().flat_map(parse_line).collect();
            super::super::total_usage(&events).unwrap()
        };
        for absurd in [1e308, -1.0, super::super::MAX_RUN_ESTIMATE_USD * 2.0] {
            assert_eq!(total(&[result(absurd)]).cost_usd, None, "{absurd}");
        }
        assert_eq!(total(&[result(12.5)]).cost_usd, Some(12.5));

        let long = "m".repeat(super::super::MAX_MODEL_NAME);
        let v = json!({"type": "result", "result": "", "total_cost_usd": 1.0,
        "modelUsage": {
            format!("{long}-one"): {"inputTokens": 10, "outputTokens": 1},
            format!("{long}-two"): {"inputTokens": 5, "outputTokens": 2, "cacheReadInputTokens": 3},
            "short": {"inputTokens": 1, "outputTokens": 1}
        }});
        let u = total(&[v]);
        assert_eq!(u.models.len(), 2, "{:?}", u.models);
        let merged = u.models.iter().find(|m| m.model == long).unwrap();
        assert_eq!(
            (
                merged.input_tokens,
                merged.output_tokens,
                merged.cache_read_tokens
            ),
            (Some(15), Some(3), Some(3))
        );
        assert_eq!(
            u.input_tokens,
            Some(16),
            "the run's totals keep every token"
        );
    }
}
