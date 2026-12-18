//! Getting the structured output out of a model response. Strict: exactly
//! one contract call, or exactly one JSON object as the whole text.

use crate::prompts::TRUNCATED_OUTPUT_ERROR;
use aai_gateway::types::{ChatResponse, StopReason};
use serde_json::Value;

/// The JSON object the model submitted, or the reason there is none, worded
/// so it can be fed back to the model.
pub(crate) fn extract(response: &ChatResponse, tool: &str) -> Result<Value, String> {
    if response.stop_reason == StopReason::MaxTokens {
        return Err(TRUNCATED_OUTPUT_ERROR.to_string());
    }

    let calls: Vec<(&str, &Value)> = response
        .tool_calls()
        .map(|(_, name, args)| (name, args))
        .collect();
    if let Some((name, _)) = calls.iter().find(|(name, _)| *name != tool) {
        return Err(format!(
            "you called the tool '{name}', which does not exist; the only tool is '{tool}'"
        ));
    }
    let value = match calls.as_slice() {
        [] => from_text(&response.text(), tool)?,
        [(_, args)] => match args {
            // Some providers hand tool arguments over as a JSON string.
            Value::String(s) => serde_json::from_str::<Value>(s)
                .map_err(|e| format!("the arguments of '{tool}' are not valid JSON: {e}"))?,
            other => (*other).clone(),
        },
        many => {
            return Err(format!(
                "you called '{tool}' {} times; call it exactly once with the complete output",
                many.len()
            ));
        }
    };
    if !value.is_object() {
        return Err("the output must be a single JSON object".to_string());
    }
    Ok(value)
}

fn from_text(text: &str, tool: &str) -> Result<Value, String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Err(format!(
            "there was no output; call '{tool}' with the complete output"
        ));
    }
    let body = strip_fence(trimmed);
    serde_json::from_str::<Value>(body).map_err(|e| {
        format!(
            "the output is not a single valid JSON object ({e}); call '{tool}', or reply with the JSON object and nothing else"
        )
    })
}

/// Remove one surrounding Markdown code fence, if the whole text is fenced.
fn strip_fence(text: &str) -> &str {
    let Some(rest) = text.strip_prefix("```") else {
        return text;
    };
    let Some(inner) = rest.strip_suffix("```") else {
        return text;
    };
    // Drop the info string ("json") on the opening line.
    match inner.find('\n') {
        Some(nl) => inner[nl + 1..].trim(),
        None => inner.trim(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aai_gateway::types::{ContentPart, Message, Role, Usage};
    use serde_json::json;

    fn response(content: Vec<ContentPart>, stop: StopReason) -> ChatResponse {
        ChatResponse {
            model: "m".into(),
            message: Message {
                role: Role::Assistant,
                content,
            },
            stop_reason: stop,
            usage: Usage::default(),
        }
    }

    fn call(name: &str, arguments: Value) -> ContentPart {
        ContentPart::ToolCall {
            id: "c1".into(),
            name: name.into(),
            arguments,
        }
    }

    #[test]
    fn takes_the_single_tool_call() {
        let r = response(
            vec![call("submit_plan", json!({"a": 1}))],
            StopReason::ToolUse,
        );
        assert_eq!(extract(&r, "submit_plan").unwrap(), json!({"a": 1}));
        let r = response(
            vec![call("submit_plan", json!("{\"a\": 2}"))],
            StopReason::ToolUse,
        );
        assert_eq!(extract(&r, "submit_plan").unwrap(), json!({"a": 2}));
    }

    #[test]
    fn accepts_json_text_with_or_without_a_fence() {
        let r = response(
            vec![ContentPart::Text {
                text: " {\"a\": 1} ".into(),
            }],
            StopReason::EndTurn,
        );
        assert_eq!(extract(&r, "t").unwrap(), json!({"a": 1}));
        let r = response(
            vec![ContentPart::Text {
                text: "```json\n{\"a\": 1}\n```".into(),
            }],
            StopReason::EndTurn,
        );
        assert_eq!(extract(&r, "t").unwrap(), json!({"a": 1}));
    }

    #[test]
    fn rejects_everything_else_with_a_reason() {
        let prose = response(
            vec![ContentPart::Text {
                text: "Here is the plan: {\"a\": 1}".into(),
            }],
            StopReason::EndTurn,
        );
        assert!(
            extract(&prose, "t")
                .unwrap_err()
                .contains("not a single valid JSON object")
        );

        let empty = response(vec![], StopReason::EndTurn);
        assert!(extract(&empty, "t").unwrap_err().contains("no output"));

        let wrong = response(vec![call("grant_admin", json!({}))], StopReason::ToolUse);
        assert!(extract(&wrong, "t").unwrap_err().contains("does not exist"));

        let twice = response(
            vec![call("t", json!({})), call("t", json!({}))],
            StopReason::ToolUse,
        );
        assert!(extract(&twice, "t").unwrap_err().contains("2 times"));

        let cut = response(vec![call("t", json!({}))], StopReason::MaxTokens);
        assert!(extract(&cut, "t").unwrap_err().contains("cut off"));

        let array = response(
            vec![ContentPart::Text { text: "[1]".into() }],
            StopReason::EndTurn,
        );
        assert!(
            extract(&array, "t")
                .unwrap_err()
                .contains("single JSON object")
        );
    }
}
