//! Output caps: `max_tokens` and thinking budgets per kind of task.
//!
//! Unbounded replies are the easiest tokens to waste. The table gives
//! conservative defaults per task kind; the owner can change them through
//! [`crate::ContextPolicy`]. Suggestions are clamped to what the model is
//! known to allow and to the room left in its context window. The values
//! are budgets chosen by us, not facts about any model.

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
    /// One step of a tool loop (the reply is mostly a tool call).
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
        (ToolStep, cap(2_048, 1_024)),
        (Plan, cap(4_096, 4_096)),
        (Code, cap(8_192, 4_096)),
        (Review, cap(3_072, 2_048)),
        (Research, cap(4_096, 2_048)),
    ])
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
