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

use super::{
    AgentEvent, MAX_MODELS, ModelTokens, Usage, brief, cut, merge_models, model_name, str_field,
};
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
            let u = v.get("stats").map(usage).unwrap_or_default();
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

/// The tokens of a run. `input_tokens` there includes the `cached` ones; here
/// they are kept apart, as each has its own price. The model is named only
/// when the run used one and every token is accounted for: thinking tokens
/// are in `total_tokens` alone, and a price on the rest would read low.
/// Shape: `StreamStats` in gemini-cli `packages/core/src/output/types.ts`.
fn usage(stats: &Value) -> Usage {
    let n = |key: &str| stats.get(key).and_then(Value::as_u64);
    let (input, output, cached) = (n("input_tokens"), n("output_tokens"), n("cached"));
    let counted = input.unwrap_or(0).saturating_add(output.unwrap_or(0));
    let model = match stats.get("models").and_then(Value::as_object) {
        Some(m) if m.len() == 1 && n("total_tokens").is_some_and(|t| t <= counted) => {
            m.keys().next().map(|name| model_name(name))
        }
        _ => None,
    };
    Usage {
        input_tokens: input.map(|i| i.saturating_sub(cached.unwrap_or(0))),
        output_tokens: output,
        cache_read_tokens: cached,
        model,
        models: per_model(stats).map(merge_models).unwrap_or_default(),
        ..Usage::default()
    }
}

/// The tokens of each model, under the same rule: only when every token of
/// every model is accounted for.
fn per_model(stats: &Value) -> Option<Vec<ModelTokens>> {
    stats
        .get("models")?
        .as_object()
        .filter(|m| m.len() <= MAX_MODELS)?
        .iter()
        .map(|(name, m)| {
            let n = |key: &str| m.get(key).and_then(Value::as_u64);
            let (input, output) = (n("input_tokens")?, n("output_tokens")?);
            let cached = n("cached");
            (n("total_tokens")? <= input.saturating_add(output)).then(|| ModelTokens {
                model: model_name(name),
                input_tokens: Some(input.saturating_sub(cached.unwrap_or(0))),
                output_tokens: Some(output),
                cache_read_tokens: cached,
                cache_write_tokens: None,
            })
        })
        .collect()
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn usage_for(total: u64, models: Value) -> Usage {
        usage(
            &json!({"total_tokens": total, "input_tokens": 100, "output_tokens": 20,
                      "cached": 60, "input": 40, "models": models}),
        )
    }

    #[test]
    fn cached_input_is_kept_apart_and_a_single_model_is_named() {
        let u = usage_for(120, json!({"gemini-x": {}}));
        assert_eq!((u.input_tokens, u.cache_read_tokens), (Some(40), Some(60)));
        assert_eq!(u.output_tokens, Some(20));
        assert_eq!(u.model.as_deref(), Some("gemini-x"));
    }

    #[test]
    fn no_model_when_tokens_are_unaccounted_for_or_several_were_used() {
        assert_eq!(usage_for(150, json!({"gemini-x": {}})).model, None);
        assert_eq!(usage_for(120, json!({"a": {}, "b": {}})).model, None);
        assert_eq!(usage(&json!({"input_tokens": 1})).model, None);
    }

    #[test]
    fn each_model_is_kept_only_when_all_are_fully_counted() {
        let models = |total: u64| {
            json!({"a": {"total_tokens": 12, "input_tokens": 10, "output_tokens": 2, "cached": 4},
                   "b": {"total_tokens": total, "input_tokens": 5, "output_tokens": 1}})
        };
        let u = usage_for(18, models(6));
        assert_eq!(u.models.len(), 2);
        assert_eq!(
            (u.models[0].input_tokens, u.models[0].cache_read_tokens),
            (Some(6), Some(4))
        );
        assert!(usage_for(18, models(9)).models.is_empty());
    }
}
