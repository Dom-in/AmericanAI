//! What fills a request: a breakdown by kind, for showing to a person.
//!
//! Counted from the request itself with a [`TokenCounter`], so the parts
//! always add up to [`TokenCounter::count_request`]. With the heuristic
//! counter every figure is an estimate and says so.

use crate::compact::SUMMARY_HEADER;
use crate::tokens::{CountSource, MESSAGE_OVERHEAD, TokenCount, TokenCounter};
use aai_gateway::{ChatRequest, ContentPart, Message};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContextPart {
    /// The system prompt: role, standing instructions, the work assigned.
    Instructions,
    /// Descriptions of the tools the model may call.
    Tools,
    /// File contents read with a file-reading tool.
    Files,
    /// Every other tool call and its result.
    ToolOutput,
    /// Messages, including the model's own notes and images.
    Conversation,
    /// The short summary older messages were condensed into.
    Summary,
}

impl ContextPart {
    /// Every part, in the order they are shown.
    pub const ALL: [Self; 6] = [
        Self::Instructions,
        Self::Tools,
        Self::Files,
        Self::ToolOutput,
        Self::Conversation,
        Self::Summary,
    ];
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContextShare {
    pub part: ContextPart,
    pub tokens: u32,
}

/// The breakdown of one request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContextMeasure {
    /// One entry per [`ContextPart`], in display order, zeros included.
    pub shares: Vec<ContextShare>,
    pub total_tokens: u32,
    pub source: CountSource,
}

/// Breaks `req` down by part. `reads_file` says which tools (by the name
/// used in the request) return the contents of a file.
pub fn measure_context(
    req: &ChatRequest,
    counter: &dyn TokenCounter,
    reads_file: &dyn Fn(&str) -> bool,
) -> ContextMeasure {
    let tool_of: HashMap<&str, &str> = req
        .messages
        .iter()
        .flat_map(|m| &m.content)
        .filter_map(|p| match p {
            ContentPart::ToolCall { id, name, .. } => Some((id.as_str(), name.as_str())),
            _ => None,
        })
        .collect();
    let mut sums: HashMap<ContextPart, TokenCount> = HashMap::new();
    let mut add = |part: ContextPart, count: TokenCount| {
        sums.entry(part)
            .and_modify(|c| *c = *c + count)
            .or_insert(count);
    };
    if let Some(system) = req.system.as_deref() {
        add(ContextPart::Instructions, counter.count_text(system));
    }
    if !req.tools.is_empty() {
        add(ContextPart::Tools, counter.count_tools(&req.tools));
    }
    for m in &req.messages {
        let parts: Vec<ContextPart> = m
            .content
            .iter()
            .map(|p| part_of(p, &tool_of, reads_file))
            .collect();
        // The per-message allowance goes with what the message starts with.
        let first = parts.first().copied().unwrap_or(ContextPart::Conversation);
        add(first, TokenCount::estimate(MESSAGE_OVERHEAD));
        for (p, part) in m.content.iter().zip(parts) {
            let one = Message {
                role: m.role,
                content: vec![p.clone()],
            };
            let mut count = counter.count_message(&one);
            count.tokens = count.tokens.saturating_sub(MESSAGE_OVERHEAD);
            add(part, count);
        }
    }
    let total = sums
        .values()
        .copied()
        .reduce(|a, b| a + b)
        .unwrap_or(TokenCount::estimate(0));
    ContextMeasure {
        shares: ContextPart::ALL
            .iter()
            .map(|&part| ContextShare {
                part,
                tokens: sums.get(&part).map_or(0, |c| c.tokens),
            })
            .collect(),
        total_tokens: total.tokens,
        source: total.source,
    }
}

fn part_of(
    p: &ContentPart,
    tool_of: &HashMap<&str, &str>,
    reads_file: &dyn Fn(&str) -> bool,
) -> ContextPart {
    match p {
        ContentPart::Text { text } if text.starts_with(SUMMARY_HEADER) => ContextPart::Summary,
        ContentPart::Text { .. } | ContentPart::Image { .. } => ContextPart::Conversation,
        ContentPart::ToolCall { .. } => ContextPart::ToolOutput,
        ContentPart::ToolResult { call_id, .. } => {
            if tool_of.get(call_id.as_str()).is_some_and(|t| reads_file(t)) {
                ContextPart::Files
            } else {
                ContextPart::ToolOutput
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compact::{CompactionSettings, DigestSummariser, Entry, compact_through};
    use crate::tokens::HeuristicCounter;
    use aai_gateway::{Role, ToolSpec};

    fn call(id: &str, name: &str) -> Message {
        Message {
            role: Role::Assistant,
            content: vec![
                ContentPart::Text {
                    text: "Looking.".into(),
                },
                ContentPart::ToolCall {
                    id: id.into(),
                    name: name.into(),
                    arguments: serde_json::json!({"path": "src/lib.rs"}),
                },
            ],
        }
    }

    fn request() -> ChatRequest {
        ChatRequest {
            system: Some("You are Ada, a developer.".into()),
            messages: vec![
                Message::user("Begin."),
                call("a", "fs_read"),
                Message::tool_result("a", "fn main() {}\n".repeat(200), false),
                call("b", "shell_run"),
                Message::tool_result("b", "ok\n".repeat(40), false),
                // A result whose call is gone counts as tool output.
                Message::tool_result("gone", "x", false),
            ],
            tools: vec![ToolSpec {
                name: "fs_read".into(),
                description: "Read a file.".into(),
                input_schema: serde_json::json!({"type": "object"}),
            }],
            ..Default::default()
        }
    }

    fn of(m: &ContextMeasure, part: ContextPart) -> u32 {
        m.shares.iter().find(|s| s.part == part).unwrap().tokens
    }

    #[test]
    fn the_parts_add_up_to_the_whole_request_and_are_estimates() {
        let req = request();
        let m = measure_context(&req, &HeuristicCounter, &|t| t == "fs_read");
        assert_eq!(m.total_tokens, HeuristicCounter.count_request(&req).tokens);
        assert_eq!(
            m.shares.iter().map(|s| s.tokens).sum::<u32>(),
            m.total_tokens
        );
        assert_eq!(m.source, CountSource::Estimate);
        assert!(of(&m, ContextPart::Files) > of(&m, ContextPart::ToolOutput));
        assert!(of(&m, ContextPart::Conversation) > 0);
        assert_eq!(of(&m, ContextPart::Summary), 0);
    }

    #[test]
    fn a_condensed_history_shows_as_a_summary() {
        let mut req = request();
        let entries: Vec<Entry> = req.messages.iter().cloned().map(Entry::turn).collect();
        let settings = CompactionSettings {
            budget_tokens: u32::MAX,
            keep_latest: 1,
            summary_allowance: 64,
        };
        let done = compact_through(
            &entries,
            3,
            &settings,
            &HeuristicCounter,
            &DigestSummariser::default(),
        )
        .unwrap()
        .expect("something to condense");
        req.messages = done.entries.into_iter().map(|e| e.message).collect();
        let m = measure_context(&req, &HeuristicCounter, &|t| t == "fs_read");
        assert!(of(&m, ContextPart::Summary) > 0);
        assert_eq!(of(&m, ContextPart::Files), 0);
        assert!(of(&m, ContextPart::ToolOutput) > 0);
    }

    #[test]
    fn an_empty_request_measures_zero() {
        let m = measure_context(&ChatRequest::default(), &HeuristicCounter, &|_| false);
        assert_eq!(m.total_tokens, 0);
        assert_eq!(m.shares.len(), ContextPart::ALL.len());
    }
}
