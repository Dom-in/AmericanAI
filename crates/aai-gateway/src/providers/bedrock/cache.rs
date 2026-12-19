//! Prompt-cache checkpoints on the Converse wire format.
//!
//! Source: Amazon Bedrock user guide, "Prompt caching for faster model
//! inference" (Converse API section and the "Supported models, Regions, and
//! explicit caching limits" table). A checkpoint is a content block
//! `{"cachePoint": {"type": "default"}}` placed after the content it closes,
//! in `system`, in a message's `content`, or in `toolConfig.tools`. At most
//! four per request for the models below. A prefix shorter than the model's
//! minimum is simply not cached; it is not an error.
//!
//! Only models the table lists get checkpoints: Claude models (system,
//! messages and tools) and Amazon Nova Pro, Lite, Micro and Nova 2 Lite
//! (system and messages only). Other models get none, since a field the
//! model does not accept can be rejected.

use crate::cache::BreakpointAt;
use crate::types::{ChatRequest, ContentPart, Role};
use serde_json::{Value, json};

/// The documented maximum number of checkpoints per request.
const MAX_POINTS: usize = 4;

/// What a Bedrock model accepts, from the documented table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Support {
    /// Minimum tokens of prefix before a checkpoint.
    pub min_tokens: u32,
    /// `toolConfig.tools` accepts a checkpoint.
    pub tools: bool,
}

/// Explicit-caching support of a Bedrock model id (base id, inference
/// profile such as `us.anthropic...`, or an ARN containing either).
pub(crate) fn support(model: &str) -> Option<Support> {
    let m = model.to_ascii_lowercase();
    let has = |s: &str| m.contains(s);
    let claude = |min_tokens| {
        Some(Support {
            min_tokens,
            tools: true,
        })
    };
    if has("amazon.nova-pro")
        || has("amazon.nova-lite")
        || has("amazon.nova-micro")
        || has("amazon.nova-2-lite")
    {
        return Some(Support {
            min_tokens: 1024,
            tools: false,
        });
    }
    if !has("anthropic.claude") {
        return None;
    }
    if has("claude-fable")
        || has("claude-mythos")
        || has("claude-haiku-5-5")
        || has("claude-sonnet-5-5")
        || has("claude-opus-5")
    {
        claude(512)
    } else if has("claude-opus-4-8") || has("claude-sonnet-5") || has("claude-sonnet-4-6") {
        claude(1024)
    } else if has("claude-opus-4-7")
        || has("claude-opus-4-6")
        || has("claude-opus-4-5")
        || has("claude-haiku-4-5")
    {
        claude(4096)
    } else {
        None
    }
}

fn point() -> Value {
    json!({"cachePoint": {"type": "default"}})
}

/// (turn, block) of the last wire block of each neutral message, following
/// the encoder's rules: blank text parts are dropped, empty messages are
/// skipped, adjacent same-role messages share a turn.
fn last_blocks(req: &ChatRequest) -> Vec<Option<(usize, usize)>> {
    let mut out = Vec::with_capacity(req.messages.len());
    let mut turns: Vec<(bool, usize)> = Vec::new();
    for m in &req.messages {
        let n = m
            .content
            .iter()
            .filter(|p| !matches!(p, ContentPart::Text { text } if text.trim().is_empty()))
            .count();
        if n == 0 {
            out.push(None);
            continue;
        }
        let assistant = m.role == Role::Assistant;
        match turns.last_mut() {
            Some((a, len)) if *a == assistant => *len += n,
            _ => turns.push((assistant, n)),
        }
        let (_, len) = turns[turns.len() - 1];
        out.push(Some((turns.len() - 1, len - 1)));
    }
    out
}

/// Adds the request's cache marks to an encoded Converse `body`, for the
/// models that take them.
pub(super) fn apply(req: &ChatRequest, body: &mut Value) {
    let Some(support) = support(&req.model) else {
        return;
    };
    let mut marks: Vec<BreakpointAt> = Vec::new();
    for m in &req.cache_breakpoints {
        if marks.len() < MAX_POINTS && !marks.contains(m) {
            marks.push(*m);
        }
    }
    let blocks = last_blocks(req);
    let mut in_messages: Vec<(usize, usize)> = Vec::new();
    for m in marks {
        match m {
            BreakpointAt::System => {
                if let Some(s) = body["system"].as_array_mut() {
                    s.push(point());
                }
            }
            // Only after the request's own tools, not the placeholder specs
            // the encoder declares for tools used earlier in the history.
            BreakpointAt::Tools if support.tools && !req.tools.is_empty() => {
                if let Some(t) = body["toolConfig"]["tools"].as_array_mut() {
                    t.push(point());
                }
            }
            BreakpointAt::Tools => {}
            BreakpointAt::Message { index } => {
                if let Some(Some(at)) = blocks.get(index)
                    && !in_messages.contains(at)
                {
                    in_messages.push(*at);
                }
            }
        }
    }
    // Insert from the back so earlier positions stay valid.
    in_messages.sort_unstable_by(|a, b| b.cmp(a));
    for (turn, block) in in_messages {
        if let Some(c) = body["messages"][turn]["content"].as_array_mut()
            && block < c.len()
        {
            c.insert(block + 1, point());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::convert::encode;
    use super::*;
    use crate::types::{Message, ToolSpec};

    fn req(model: &str, marks: Vec<BreakpointAt>) -> ChatRequest {
        ChatRequest {
            model: model.into(),
            system: Some("Be brief.".into()),
            messages: vec![
                Message::user("look"),
                Message::user(" "),
                Message::assistant("ok"),
                Message::tool_result("t1", "found", false),
                Message::user("and?"),
            ],
            tools: vec![ToolSpec {
                name: "lookup".into(),
                description: "Look up".into(),
                input_schema: json!({"type": "object"}),
            }],
            cache_breakpoints: marks,
            ..ChatRequest::default()
        }
    }

    #[test]
    fn claude_gets_points_in_system_tools_and_messages() {
        let marks = vec![
            BreakpointAt::Tools,
            BreakpointAt::System,
            BreakpointAt::Message { index: 3 },
        ];
        let b = encode(&req("us.anthropic.claude-sonnet-5-5", marks)).unwrap();
        assert_eq!(b["system"][1], point());
        assert_eq!(b["toolConfig"]["tools"][1], point());
        // Messages 3 and 4 (tool result + user text) share the last turn:
        // the point follows the tool result, before the newer text.
        let last = &b["messages"][2]["content"];
        assert!(last[0].get("toolResult").is_some());
        assert_eq!(last[1], point());
        assert_eq!(last[2]["text"], "and?");
        assert_eq!(b.to_string().matches("cachePoint").count(), 3);
    }

    #[test]
    fn at_most_four_points_and_none_for_unlisted_models() {
        let many: Vec<BreakpointAt> = (0..5)
            .map(|index| BreakpointAt::Message { index })
            .chain([BreakpointAt::System])
            .collect();
        let b = encode(&req("anthropic.claude-opus-5-5", many.clone())).unwrap();
        assert_eq!(
            b.to_string().matches("cachePoint").count(),
            3,
            "the first four marks; message 1 is blank"
        );
        for model in [
            "meta.llama3-70b-instruct-v1:0",
            "anthropic.claude-v2",
            "mistral.large",
        ] {
            let b = encode(&req(model, many.clone())).unwrap();
            assert!(!b.to_string().contains("cachePoint"), "{model}");
        }
    }

    #[test]
    fn nova_takes_no_tool_point() {
        let marks = vec![BreakpointAt::Tools, BreakpointAt::System];
        let b = encode(&req("us.amazon.nova-pro-v1:0", marks)).unwrap();
        assert_eq!(b["system"][1], point());
        assert!(!b["toolConfig"].to_string().contains("cachePoint"));
    }

    #[test]
    fn documented_minimums() {
        let min = |m: &str| support(m).map(|s| s.min_tokens);
        assert_eq!(min("anthropic.claude-opus-5-5"), Some(512));
        assert_eq!(min("anthropic.claude-sonnet-4-6"), Some(1024));
        assert_eq!(min("anthropic.claude-opus-4-7"), Some(4096));
        assert_eq!(min("anthropic.claude-haiku-4-5-20251001-v1:0"), Some(4096));
        assert_eq!(min("amazon.nova-micro-v1:0"), Some(1024));
        assert_eq!(min("amazon.titan-text-express-v1"), None);
    }
}
