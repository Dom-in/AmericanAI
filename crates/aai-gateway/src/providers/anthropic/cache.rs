//! Prompt-cache marks on the Anthropic wire format.
//!
//! The caller's `ChatRequest::cache_breakpoints` say where; the encoder puts
//! `cache_control` on the last system block, the last tool, or the last
//! content block of a message. Anthropic allows at most four marks; extra
//! ones are dropped here rather than sent and rejected.

use serde_json::{Value, json};

/// The documented maximum number of `cache_control` marks per request.
pub(super) const MAX_MARKS: usize = 4;

/// The first `MAX_MARKS` distinct marks, in the caller's priority order.
pub(super) fn limit(marks: &[crate::cache::BreakpointAt]) -> Vec<crate::cache::BreakpointAt> {
    let mut out = Vec::with_capacity(MAX_MARKS);
    for m in marks {
        if out.len() == MAX_MARKS {
            break;
        }
        if !out.contains(m) {
            out.push(*m);
        }
    }
    out
}

/// The default (5-minute) cache mark.
pub(super) fn ephemeral() -> Value {
    json!({"type": "ephemeral"})
}

#[cfg(test)]
mod tests {
    use super::super::AnthropicProvider;
    use crate::cache::BreakpointAt;
    use crate::types::*;
    use serde_json::json;

    fn req(marks: Vec<BreakpointAt>) -> ChatRequest {
        ChatRequest {
            model: "claude-opus-5-5".into(),
            system: Some("rules".into()),
            messages: vec![
                Message::user("task"),
                Message::assistant("ok"),
                Message::user("next"),
            ],
            tools: vec![
                ToolSpec {
                    name: "a".into(),
                    description: "A".into(),
                    input_schema: json!({"type": "object"}),
                },
                ToolSpec {
                    name: "b".into(),
                    description: "B".into(),
                    input_schema: json!({"type": "object"}),
                },
            ],
            cache_breakpoints: marks,
            ..Default::default()
        }
    }

    #[test]
    fn no_marks_keeps_the_plain_wire_format() {
        let b = AnthropicProvider::encode(&req(vec![]), false);
        assert_eq!(b["system"], json!("rules"));
        assert!(!b.to_string().contains("cache_control"));
    }

    #[test]
    fn marks_land_on_system_last_tool_and_message_block() {
        let b = AnthropicProvider::encode(
            &req(vec![
                BreakpointAt::Tools,
                BreakpointAt::System,
                BreakpointAt::Message { index: 2 },
            ]),
            false,
        );
        assert_eq!(b["system"][0]["text"], "rules");
        assert_eq!(b["system"][0]["cache_control"]["type"], "ephemeral");
        assert!(b["tools"][0].get("cache_control").is_none());
        assert_eq!(b["tools"][1]["cache_control"]["type"], "ephemeral");
        assert_eq!(
            b["messages"][2]["content"][0]["cache_control"]["type"],
            "ephemeral"
        );
        assert!(
            b["messages"][0]["content"][0]
                .get("cache_control")
                .is_none()
        );
        assert_eq!(b.to_string().matches("cache_control").count(), 3);
    }

    #[test]
    fn never_more_than_four_marks_and_bad_indexes_are_ignored() {
        let b = AnthropicProvider::encode(
            &req(vec![
                BreakpointAt::Tools,
                BreakpointAt::System,
                BreakpointAt::Message { index: 0 },
                BreakpointAt::Message { index: 1 },
                BreakpointAt::Message { index: 2 },
                BreakpointAt::Message { index: 99 },
            ]),
            false,
        );
        assert_eq!(b.to_string().matches("cache_control").count(), 4);
    }

    #[test]
    fn cached_usage_is_summed_into_input() {
        let u = super::super::usage(&json!({
            "input_tokens": 10, "cache_read_input_tokens": 900,
            "cache_creation_input_tokens": 90, "output_tokens": 5
        }));
        assert_eq!(u.input_tokens, Some(1000));
        assert_eq!(u.cache_read_tokens, Some(900));
        assert_eq!(u.cache_write_tokens, Some(90));
        let plain = super::super::usage(&json!({"input_tokens": 10, "output_tokens": 5}));
        assert_eq!(plain.cache_read_tokens, None);
        assert_eq!(plain.input_tokens, Some(10));
    }
}
