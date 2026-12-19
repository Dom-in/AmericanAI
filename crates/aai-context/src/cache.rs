//! Prompt-cache planning.
//!
//! Providers that cache prompts reuse work only for an identical prefix. The
//! plan puts the static parts first, in a deterministic order, and says
//! where explicit cache breakpoints should go. No provider is called; the
//! gateway encodes the plan in its wire format (for example Anthropic sends
//! tools before system, which is still a static prefix).

use crate::tokens::TokenCounter;
use aai_gateway::{Message, ToolSpec};
use serde::{Deserialize, Serialize};

/// What a provider offers for prompt caching.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CacheCapability {
    /// No caching, or not known.
    #[default]
    None,
    /// Provider caches identical prefixes on its own (OpenAI, DeepSeek...).
    AutomaticPrefix { min_prefix_tokens: u32 },
    /// Caller marks breakpoints (Anthropic-style), at most `max_breakpoints`,
    /// each covering a prefix of at least `min_tokens`.
    ExplicitBreakpoints {
        max_breakpoints: u8,
        min_tokens: u32,
    },
}

/// The request parts, before ordering.
#[derive(Debug, Clone, Default)]
pub struct CacheInput {
    pub system: Option<String>,
    pub tools: Vec<ToolSpec>,
    /// Context that stays the same across turns (task brief, pinned notes).
    pub pinned: Vec<Message>,
    pub history: Vec<Message>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "at", rename_all = "snake_case")]
pub enum BreakpointAt {
    /// After the system prompt.
    System,
    /// After the last tool schema: the end of the fully static prefix.
    Tools,
    /// After `messages[index]` in the plan's message list.
    Message { index: usize },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Breakpoint {
    pub at: BreakpointAt,
    /// Estimated tokens of the prefix this breakpoint closes.
    pub prefix_tokens: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CachePlan {
    pub system: Option<String>,
    /// Sorted by name, each schema with object keys in sorted order.
    pub tools: Vec<ToolSpec>,
    /// Pinned context first, then history.
    pub messages: Vec<Message>,
    /// Number of leading `messages` that are pinned context.
    pub pinned_len: usize,
    /// In prefix order. Empty unless the capability is explicit.
    pub breakpoints: Vec<Breakpoint>,
    /// Estimated tokens of system + tools + pinned: the part that should hit
    /// the cache on every turn. An estimate.
    pub stable_prefix_tokens: u32,
}

/// Recursively sorts object keys, so equal schemas serialise identically
/// whatever order they were built in.
pub fn canonical_json(v: &serde_json::Value) -> serde_json::Value {
    match v {
        serde_json::Value::Object(m) => {
            let mut keys: Vec<&String> = m.keys().collect();
            keys.sort();
            let mut out = serde_json::Map::new();
            for k in keys {
                out.insert(k.clone(), canonical_json(&m[k]));
            }
            serde_json::Value::Object(out)
        }
        serde_json::Value::Array(a) => {
            serde_json::Value::Array(a.iter().map(canonical_json).collect())
        }
        other => other.clone(),
    }
}

/// Tools in deterministic order: by name, then by canonical schema text.
pub fn sort_tools(tools: &[ToolSpec]) -> Vec<ToolSpec> {
    let mut out: Vec<ToolSpec> = tools
        .iter()
        .map(|t| ToolSpec {
            name: t.name.clone(),
            description: t.description.clone(),
            input_schema: canonical_json(&t.input_schema),
        })
        .collect();
    out.sort_by(|a, b| {
        a.name
            .cmp(&b.name)
            .then_with(|| a.input_schema.to_string().cmp(&b.input_schema.to_string()))
    });
    out
}

pub fn plan_cache(
    input: &CacheInput,
    cap: CacheCapability,
    counter: &dyn TokenCounter,
) -> CachePlan {
    let tools = sort_tools(&input.tools);
    let mut messages = input.pinned.clone();
    messages.extend(input.history.iter().cloned());
    let pinned_len = input.pinned.len();

    let sys_t = input
        .system
        .as_deref()
        .map_or(0, |s| counter.count_text(s).tokens);
    let after_tools = sys_t + counter.count_tools(&tools).tokens;
    let mut cumulative = Vec::with_capacity(messages.len());
    let mut acc = after_tools;
    for m in &messages {
        acc = acc.saturating_add(counter.count_message(m).tokens);
        cumulative.push(acc);
    }
    let stable_prefix_tokens = if pinned_len > 0 {
        cumulative[pinned_len - 1]
    } else {
        after_tools
    };

    let mut breakpoints = Vec::new();
    if let CacheCapability::ExplicitBreakpoints {
        max_breakpoints,
        min_tokens,
    } = cap
    {
        // Candidates in priority order: the static prefix (reused by every
        // turn), the end of the conversation (reused by the next turn), the
        // end of pinned context, the system prompt alone.
        let mut candidates: Vec<Breakpoint> = Vec::new();
        if input.system.is_some() || !tools.is_empty() {
            let at = if tools.is_empty() {
                BreakpointAt::System
            } else {
                BreakpointAt::Tools
            };
            candidates.push(Breakpoint {
                at,
                prefix_tokens: after_tools,
            });
        }
        if let Some(&last) = cumulative.last() {
            candidates.push(Breakpoint {
                at: BreakpointAt::Message {
                    index: messages.len() - 1,
                },
                prefix_tokens: last,
            });
        }
        if pinned_len > 0 {
            candidates.push(Breakpoint {
                at: BreakpointAt::Message {
                    index: pinned_len - 1,
                },
                prefix_tokens: cumulative[pinned_len - 1],
            });
        }
        if input.system.is_some() && !tools.is_empty() {
            candidates.push(Breakpoint {
                at: BreakpointAt::System,
                prefix_tokens: sys_t,
            });
        }
        for c in candidates {
            if breakpoints.len() >= usize::from(max_breakpoints) {
                break;
            }
            if c.prefix_tokens >= min_tokens
                && !breakpoints.iter().any(|b: &Breakpoint| b.at == c.at)
            {
                breakpoints.push(c);
            }
        }
        breakpoints.sort_by_key(|b| (order_key(b.at), b.prefix_tokens));
    }

    CachePlan {
        system: input.system.clone(),
        tools,
        messages,
        pinned_len,
        breakpoints,
        stable_prefix_tokens,
    }
}

fn order_key(at: BreakpointAt) -> (u8, usize) {
    match at {
        BreakpointAt::System => (0, 0),
        BreakpointAt::Tools => (1, 0),
        BreakpointAt::Message { index } => (2, index),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tokens::HeuristicCounter;
    use serde_json::json;

    fn tool(name: &str, schema: serde_json::Value) -> ToolSpec {
        ToolSpec {
            name: name.into(),
            description: format!("{name} tool"),
            input_schema: schema,
        }
    }

    fn input() -> CacheInput {
        CacheInput {
            system: Some("You are a careful engineer. ".repeat(100)),
            tools: vec![
                tool("b", json!({"type":"object","properties":{"z":{},"a":{}}})),
                tool("a", json!({"type":"object"})),
            ],
            pinned: vec![Message::user("Task: fix the build. ".repeat(50))],
            history: vec![Message::user("hi"), Message::assistant("hello")],
        }
    }

    #[test]
    fn order_is_stable_whatever_the_input_order() {
        let a = input();
        let mut b = input();
        b.tools.reverse();
        let pa = plan_cache(&a, CacheCapability::None, &HeuristicCounter);
        let pb = plan_cache(&b, CacheCapability::None, &HeuristicCounter);
        assert_eq!(pa.tools, pb.tools);
        assert_eq!(pa.tools[0].name, "a");
        assert_eq!(pa.messages[0], a.pinned[0]);
        assert_eq!(pa.pinned_len, 1);
        assert!(pa.breakpoints.is_empty());
    }

    #[test]
    fn canonical_json_sorts_nested_keys() {
        let v = canonical_json(&json!({"b":{"y":1,"x":2},"a":[{"d":1,"c":2}]}));
        assert_eq!(v.to_string(), r#"{"a":[{"c":2,"d":1}],"b":{"x":2,"y":1}}"#);
    }

    #[test]
    fn explicit_breakpoints_respect_max_and_minimum() {
        let cap = CacheCapability::ExplicitBreakpoints {
            max_breakpoints: 2,
            min_tokens: 100,
        };
        let p = plan_cache(&input(), cap, &HeuristicCounter);
        assert_eq!(p.breakpoints.len(), 2);
        assert_eq!(p.breakpoints[0].at, BreakpointAt::Tools);
        assert_eq!(p.breakpoints[1].at, BreakpointAt::Message { index: 2 });
        assert!(p.breakpoints.iter().all(|b| b.prefix_tokens >= 100));

        let huge_min = CacheCapability::ExplicitBreakpoints {
            max_breakpoints: 4,
            min_tokens: u32::MAX,
        };
        assert!(
            plan_cache(&input(), huge_min, &HeuristicCounter)
                .breakpoints
                .is_empty()
        );
    }

    #[test]
    fn four_breakpoints_are_in_prefix_order_and_distinct() {
        let cap = CacheCapability::ExplicitBreakpoints {
            max_breakpoints: 4,
            min_tokens: 1,
        };
        let p = plan_cache(&input(), cap, &HeuristicCounter);
        assert_eq!(p.breakpoints.len(), 4);
        let toks: Vec<u32> = p.breakpoints.iter().map(|b| b.prefix_tokens).collect();
        assert!(toks.windows(2).all(|w| w[0] <= w[1]), "{toks:?}");
    }

    #[test]
    fn empty_request_plans_nothing() {
        let cap = CacheCapability::ExplicitBreakpoints {
            max_breakpoints: 4,
            min_tokens: 0,
        };
        let p = plan_cache(&CacheInput::default(), cap, &HeuristicCounter);
        assert!(p.breakpoints.is_empty());
        assert_eq!(p.stable_prefix_tokens, 0);
    }
}
