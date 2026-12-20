//! Output caps: `max_tokens` and thinking budgets per kind of task.
//!
//! Unbounded replies are the easiest tokens to waste. The table gives
//! conservative defaults per task kind; the owner can change them through
//! [`crate::ContextPolicy`]. Suggestions are clamped to what the model is
//! known to allow and to the room left in its context window. The values
//! are budgets chosen by us, not facts about any model.
//!
//! A tool-calling step is never capped below [`TaskKind::ToolStep`]: its
//! reply carries the tool call's arguments (a whole file for a write, a
//! patch, a long command), and a cut-off reply leaves those arguments
//! incomplete. No default is above 8192 tokens, the output most current
//! models accept, because the runtime does not always know a model's real
//! output limit; the owner can raise any value in the policy.

use aai_gateway::{ModelInfo, Support};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskKind {
    /// Short answer or status reply.
    Chat,
    /// Label, route or yes/no.
    Classify,
    /// Summaries, including history compaction.
    Summarise,
    /// One step of a tool loop (the reply is mostly a tool call, whose
    /// arguments can be a whole file).
    ToolStep,
    Plan,
    Code,
    Review,
    Research,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutputCap {
    pub max_tokens: u32,
    /// Thinking budget where the model supports reasoning; 0 = off.
    pub thinking_tokens: u32,
}

/// The default table.
pub fn default_caps() -> BTreeMap<TaskKind, OutputCap> {
    use TaskKind::*;
    let cap = |max_tokens, thinking_tokens| OutputCap {
        max_tokens,
        thinking_tokens,
    };
    BTreeMap::from([
        (Chat, cap(1_024, 0)),
        (Classify, cap(256, 0)),
        (Summarise, cap(1_536, 0)),
        (ToolStep, cap(8_192, 1_024)),
        (Plan, cap(4_096, 4_096)),
        (Code, cap(8_192, 4_096)),
        (Review, cap(3_072, 2_048)),
        (Research, cap(4_096, 2_048)),
    ])
}

impl TaskKind {
    /// The kind for a run's purpose label (`ModelNeeds::task_kind`, such as
    /// "rust_development" or "code_review"). `None` when the label says
    /// nothing we recognise.
    pub fn from_purpose(purpose: &str) -> Option<TaskKind> {
        let p = purpose.to_ascii_lowercase();
        let has = |words: &[&str]| words.iter().any(|w| p.contains(w));
        Some(if has(&["review", "audit"]) {
            TaskKind::Review
        } else if has(&["summar", "digest", "compact"]) {
            TaskKind::Summarise
        } else if has(&["classif", "triage", "route", "label"]) {
            TaskKind::Classify
        } else if has(&["research", "investigat", "analys"]) {
            TaskKind::Research
        } else if has(&["plan", "design", "architect"]) {
            TaskKind::Plan
        } else if has(&[
            "code", "coding", "develop", "program", "engineer", "debug", "fix", "refactor", "rust",
            "test",
        ]) {
            TaskKind::Code
        } else if has(&["chat", "reply", "answer", "support"]) {
            TaskKind::Chat
        } else {
            return None;
        })
    }
}

/// Caps for one request of an agent run. `tool_calling` is true when the
/// request offers tools: the cap is then the larger of the purpose's and
/// [`TaskKind::ToolStep`]'s, so a tool call's arguments fit. `None` when
/// neither tools nor a known purpose say what the reply is (the provider's
/// default then applies).
pub fn step_caps(
    purpose: Option<&str>,
    tool_calling: bool,
    table: &BTreeMap<TaskKind, OutputCap>,
    model: &ModelInfo,
    input_tokens: Option<u32>,
) -> Option<CapSuggestion> {
    let kind = purpose.and_then(TaskKind::from_purpose);
    let max_of = |k: TaskKind| {
        table
            .get(&k)
            .copied()
            .or_else(|| default_caps().get(&k).copied())
            .map_or(0, |c| c.max_tokens)
    };
    let kind = match (kind, tool_calling) {
        (Some(k), true) if max_of(k) >= max_of(TaskKind::ToolStep) => k,
        (_, true) => TaskKind::ToolStep,
        (Some(k), false) => k,
        (None, false) => return None,
    };
    Some(suggest_caps(kind, table, model, input_tokens))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClampReason {
    ModelMaxOutput,
    ContextRemaining,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct CapSuggestion {
    pub max_tokens: u32,
    /// `None` when the model does not support reasoning or the cap leaves no
    /// room for it. Always below `max_tokens` when present.
    pub thinking_tokens: Option<u32>,
    pub clamped_by: Option<ClampReason>,
}

/// Suggests caps for `kind` on `model`. `input_tokens` (estimated size of
/// the request) lets the cap respect the remaining context window.
pub fn suggest_caps(
    kind: TaskKind,
    table: &BTreeMap<TaskKind, OutputCap>,
    model: &ModelInfo,
    input_tokens: Option<u32>,
) -> CapSuggestion {
    let base = table
        .get(&kind)
        .copied()
        .or_else(|| default_caps().get(&kind).copied())
        .unwrap_or(OutputCap {
            max_tokens: 1_024,
            thinking_tokens: 0,
        });
    let mut max = base.max_tokens.max(1);
    let mut clamped_by = None;
    if let Some(m) = model.max_output_tokens.filter(|m| max > *m) {
        max = m.max(1);
        clamped_by = Some(ClampReason::ModelMaxOutput);
    }
    if let (Some(window), Some(input)) = (model.context_window, input_tokens) {
        let room = window.saturating_sub(input).max(1);
        if max > room {
            max = room;
            clamped_by = Some(ClampReason::ContextRemaining);
        }
    }
    let thinking_tokens = (model.capabilities.reasoning != Support::No && base.thinking_tokens > 0)
        .then(|| base.thinking_tokens.min(max / 2))
        .filter(|t| *t > 0);
    CapSuggestion {
        max_tokens: max,
        thinking_tokens,
        clamped_by,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_used_and_unclamped_without_limits() {
        let m = ModelInfo::basic("m");
        let s = suggest_caps(TaskKind::Classify, &default_caps(), &m, None);
        assert_eq!(s.max_tokens, 256);
        assert_eq!(s.clamped_by, None);
    }

    #[test]
    fn clamped_to_model_and_context() {
        let mut m = ModelInfo::basic("m");
        m.max_output_tokens = Some(2_000);
        let s = suggest_caps(TaskKind::Code, &default_caps(), &m, None);
        assert_eq!(
            (s.max_tokens, s.clamped_by),
            (2_000, Some(ClampReason::ModelMaxOutput))
        );
        m.context_window = Some(10_000);
        let s = suggest_caps(TaskKind::Code, &default_caps(), &m, Some(9_500));
        assert_eq!(
            (s.max_tokens, s.clamped_by),
            (500, Some(ClampReason::ContextRemaining))
        );
    }

    #[test]
    fn thinking_only_for_reasoning_models_and_below_max() {
        let mut m = ModelInfo::basic("m");
        m.capabilities.reasoning = Support::No;
        assert_eq!(
            suggest_caps(TaskKind::Plan, &default_caps(), &m, None).thinking_tokens,
            None
        );
        m.capabilities.reasoning = Support::Yes;
        m.max_output_tokens = Some(3_000);
        let s = suggest_caps(TaskKind::Plan, &default_caps(), &m, None);
        assert!(s.thinking_tokens.unwrap() < s.max_tokens);
    }

    #[test]
    fn tool_steps_get_room_for_their_arguments_per_purpose() {
        let m = ModelInfo::basic("m");
        let t = default_caps();
        let tool_step = t[&TaskKind::ToolStep].max_tokens;
        // A whole-file write of a few hundred lines must fit in one call.
        assert!(tool_step >= 8_192);
        let max = |p: Option<&str>, tools| step_caps(p, tools, &t, &m, None).map(|s| s.max_tokens);
        // Tool-calling steps are never below the tool-step cap, whatever
        // the purpose (a "chat" employee can still write a file).
        assert_eq!(max(Some("customer_chat"), true), Some(tool_step));
        assert_eq!(max(Some("classify_tickets"), true), Some(tool_step));
        assert_eq!(max(None, true), Some(tool_step));
        assert_eq!(
            max(Some("rust_development"), true),
            Some(t[&TaskKind::Code].max_tokens)
        );
        // Without tools the purpose decides; an unknown purpose sets nothing.
        assert_eq!(
            max(Some("customer_chat"), false),
            Some(t[&TaskKind::Chat].max_tokens)
        );
        assert_eq!(max(Some("agent_run"), false), None);
        assert_eq!(max(None, false), None);
        // Still clamped to the model.
        let mut small = ModelInfo::basic("m");
        small.max_output_tokens = Some(4_096);
        assert_eq!(
            step_caps(None, true, &t, &small, None).unwrap().max_tokens,
            4_096
        );
        // An owner who raises the code cap gets it for code tool steps.
        let mut raised = default_caps();
        raised.insert(
            TaskKind::Code,
            OutputCap {
                max_tokens: 32_000,
                thinking_tokens: 0,
            },
        );
        assert_eq!(
            step_caps(Some("coding"), true, &raised, &m, None)
                .unwrap()
                .max_tokens,
            32_000
        );
    }

    #[test]
    fn purposes_map_to_kinds() {
        assert_eq!(
            TaskKind::from_purpose("rust_development"),
            Some(TaskKind::Code)
        );
        assert_eq!(
            TaskKind::from_purpose("code_review"),
            Some(TaskKind::Review)
        );
        assert_eq!(
            TaskKind::from_purpose("market_research"),
            Some(TaskKind::Research)
        );
        assert_eq!(
            TaskKind::from_purpose("history_summary"),
            Some(TaskKind::Summarise)
        );
        assert_eq!(TaskKind::from_purpose("general"), None);
    }

    #[test]
    fn table_overrides_defaults() {
        let mut t = default_caps();
        t.insert(
            TaskKind::Chat,
            OutputCap {
                max_tokens: 77,
                thinking_tokens: 0,
            },
        );
        let s = suggest_caps(TaskKind::Chat, &t, &ModelInfo::basic("m"), None);
        assert_eq!(s.max_tokens, 77);
    }
}
