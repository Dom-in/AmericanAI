//! History compaction.
//!
//! When the history's estimated size exceeds the budget, older turns are
//! replaced by one summary record. The rules (the owner's: "never lose
//! conversation history, tool calls, task state or important context"):
//!
//! - this shapes the *request* only; the full transcript stays in the
//!   caller's store, and every replaced entry is handed back in
//!   [`Compacted::archived`] so the caller can keep it;
//! - a tool call and its results form one unit, summarised together or kept
//!   together, so no call or result is ever orphaned; the summary names
//!   every tool call it covers;
//! - pinned entries (task statement, acceptance criteria, decisions,
//!   anything marked pinned) and the latest N units are never touched; the
//!   system prompt is outside the history and always kept;
//! - the summary is built from earlier conversation (tool output,
//!   repository and web text), so it is untrusted: it is sent fenced and
//!   labelled as data, with any fake fence inside defused and the closing
//!   fence kept even when the summary is cut (see `fence`);
//! - the summary text comes from a caller-supplied [`Summariser`]; this
//!   crate makes no model call. Async callers use [`plan_compaction`] and
//!   [`apply_compaction`] around their own model call.

use crate::fence::fence_summary;
use crate::tokens::TokenCounter;
use aai_gateway::{ContentPart, Message, Role};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::ops::Range;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EntryKind {
    /// Ordinary conversation; may be summarised.
    Turn,
    /// The task statement. Pinned.
    Task,
    /// Acceptance criteria. Pinned.
    Acceptance,
    /// A recorded decision. Pinned.
    Decision,
    /// Anything else the caller wants kept verbatim.
    Pinned,
    /// An earlier summary; may be folded into a newer one.
    Summary,
}

impl EntryKind {
    pub fn is_pinned(self) -> bool {
        !matches!(self, Self::Turn | Self::Summary)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    pub message: Message,
    pub kind: EntryKind,
}

impl Entry {
    pub fn turn(message: Message) -> Self {
        Self {
            message,
            kind: EntryKind::Turn,
        }
    }
    pub fn pinned(message: Message, kind: EntryKind) -> Self {
        Self { message, kind }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompactionSettings {
    /// Estimated tokens the history may use.
    pub budget_tokens: u32,
    /// Units at the end that are never summarised (a unit is one message,
    /// or an assistant tool-call message with all its results).
    pub keep_latest: usize,
    /// Tokens assumed for the summary when planning.
    pub summary_allowance: u32,
}

impl Default for CompactionSettings {
    fn default() -> Self {
        Self {
            budget_tokens: 24_000,
            keep_latest: 6,
            summary_allowance: 1_024,
        }
    }
}

/// Splits entries into units: ranges that must stay together.
///
/// A unit runs from a tool call to the last of its results, including
/// anything in between, so a call and its results are never split. A tool
/// message with no matching earlier call (malformed history) joins the
/// unit before it.
pub fn units(entries: &[Entry]) -> Vec<Range<usize>> {
    let mut call_at: std::collections::HashMap<&str, usize> = std::collections::HashMap::new();
    // reach[i]: the last entry that must share a unit with entry i.
    let mut reach: Vec<usize> = (0..entries.len()).collect();
    let mut joins_previous = vec![false; entries.len()];
    for (i, e) in entries.iter().enumerate() {
        let mut matched_any = false;
        let mut has_result = false;
        for p in &e.message.content {
            match p {
                ContentPart::ToolCall { id, .. } => {
                    call_at.insert(id.as_str(), i);
                }
                ContentPart::ToolResult { call_id, .. } => {
                    has_result = true;
                    if let Some(&j) = call_at.get(call_id.as_str()) {
                        reach[j] = reach[j].max(i);
                        matched_any = true;
                    }
                }
                _ => {}
            }
        }
        let tool_msg = e.message.role == Role::Tool || has_result;
        joins_previous[i] = tool_msg && !matched_any && i > 0;
    }
    let mut out: Vec<Range<usize>> = Vec::new();
    let mut i = 0;
    while i < entries.len() {
        let start = i;
        let mut end = reach[i];
        i += 1;
        while i <= end || (i < entries.len() && joins_previous[i]) {
            end = end.max(reach[i]);
            i += 1;
        }
        out.push(start..i);
    }
    out
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompactionPlan {
    /// Entry indices to replace, ascending; whole units only.
    pub summarise: Vec<usize>,
    pub before_tokens: u32,
    /// Estimate after compaction, using the summary allowance.
    pub planned_after_tokens: u32,
    /// Whether the plan is expected to meet the budget.
    pub fits: bool,
}

/// `None` when the history already fits or nothing may be summarised.
pub fn plan_compaction(
    entries: &[Entry],
    settings: &CompactionSettings,
    counter: &dyn TokenCounter,
) -> Option<CompactionPlan> {
    plan_compaction_through(entries, 0, settings, counter)
}

/// As [`plan_compaction`], but every unit that ends at or before entry
/// `through` is summarised even when the history fits the budget (a person
/// asked for it). Pinned entries and the latest units stay as they are.
pub fn plan_compaction_through(
    entries: &[Entry],
    through: usize,
    settings: &CompactionSettings,
    counter: &dyn TokenCounter,
) -> Option<CompactionPlan> {
    let sizes: Vec<u32> = entries
        .iter()
        .map(|e| counter.count_message(&e.message).tokens)
        .collect();
    let before: u32 = sizes.iter().fold(0u32, |a, s| a.saturating_add(*s));
    let over_budget = before > settings.budget_tokens;
    if !over_budget && through == 0 {
        return None;
    }
    let units = units(entries);
    let eligible_end = units.len().saturating_sub(settings.keep_latest);
    let mut summarise = Vec::new();
    let mut removed = 0u32;
    for u in &units[..eligible_end] {
        if entries[u.clone()].iter().any(|e| e.kind.is_pinned()) {
            continue;
        }
        if u.end > through {
            let after = (before - removed).saturating_add(settings.summary_allowance);
            if !over_budget || (!summarise.is_empty() && after <= settings.budget_tokens) {
                break;
            }
        }
        removed += sizes[u.clone()].iter().sum::<u32>();
        summarise.extend(u.clone());
    }
    if summarise.is_empty() {
        return None;
    }
    let planned_after_tokens = (before - removed).saturating_add(settings.summary_allowance);
    Some(CompactionPlan {
        summarise,
        before_tokens: before,
        planned_after_tokens,
        fits: planned_after_tokens <= settings.budget_tokens,
    })
}

/// Where a compaction asked for now would end: the entry after the last unit
/// that may be summarised while the latest `keep_latest` units stay. 0 when
/// the history is too short. Pass it to [`compact_through`], now and for
/// every later request, so the summarised part stays the same.
pub fn compaction_boundary(entries: &[Entry], keep_latest: usize) -> usize {
    let units = units(entries);
    units[..units.len().saturating_sub(keep_latest)]
        .last()
        .map_or(0, |u| u.end)
}

#[derive(Debug, Clone, PartialEq)]
pub struct Compacted {
    /// The history to send: the summary at the place of the first replaced
    /// entry, everything else in its original order.
    pub entries: Vec<Entry>,
    /// The replaced entries, unchanged, for the caller to keep.
    pub archived: Vec<Entry>,
    pub summary_index: usize,
}

/// Tool calls in `entries` as `name (id)`.
pub fn tool_calls_in(entries: &[Entry]) -> Vec<String> {
    entries
        .iter()
        .flat_map(|e| e.message.content.iter())
        .filter_map(|p| match p {
            ContentPart::ToolCall { id, name, .. } => Some(format!("{name} ({id})")),
            _ => None,
        })
        .collect()
}

/// How every summary record starts; also how the context meter knows one.
pub(crate) const SUMMARY_HEADER: &str = "[Summary of ";

pub fn apply_compaction(entries: &[Entry], plan: &CompactionPlan, summary: &str) -> Compacted {
    let replaced: BTreeSet<usize> = plan.summarise.iter().copied().collect();
    let archived: Vec<Entry> = plan.summarise.iter().map(|&i| entries[i].clone()).collect();
    let calls = tool_calls_in(&archived);
    let mut header = format!(
        "{SUMMARY_HEADER}{} earlier messages, replaced to save space. The full record is kept.",
        archived.len()
    );
    if !calls.is_empty() {
        header.push_str(&format!(
            " Tool calls covered, each with its result: {}.",
            calls.join(", ")
        ));
    }
    header.push(']');
    let record = Entry {
        message: Message::user(fence_summary(&header, summary)),
        kind: EntryKind::Summary,
    };
    let first = plan.summarise.first().copied().unwrap_or(0);
    let mut out = Vec::with_capacity(entries.len() - archived.len() + 1);
    let mut summary_index = 0;
    for (i, e) in entries.iter().enumerate() {
        if i == first {
            summary_index = out.len();
            out.push(record.clone());
        }
        if !replaced.contains(&i) {
            out.push(e.clone());
        }
    }
    Compacted {
        entries: out,
        archived,
        summary_index,
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("summary failed: {0}")]
pub struct SummaryError(pub String);

/// Writes the summary text (typically a call to a cheap model).
pub trait Summariser {
    fn summarise(&self, entries: &[Entry]) -> Result<String, SummaryError>;
}

/// No model: a deterministic digest of each replaced message's opening.
/// Use when no summariser model is available.
#[derive(Debug, Clone, Copy)]
pub struct DigestSummariser {
    pub chars_per_message: usize,
}

impl Default for DigestSummariser {
    fn default() -> Self {
        Self {
            chars_per_message: 160,
        }
    }
}

impl Summariser for DigestSummariser {
    fn summarise(&self, entries: &[Entry]) -> Result<String, SummaryError> {
        let cut = |s: &str| -> String {
            let one_line = s.split_whitespace().collect::<Vec<_>>().join(" ");
            match one_line.char_indices().nth(self.chars_per_message) {
                Some((i, _)) => format!("{}...", &one_line[..i]),
                None => one_line,
            }
        };
        let mut lines = Vec::new();
        for e in entries {
            let who = match e.message.role {
                Role::User => "user",
                Role::Assistant => "assistant",
                Role::Tool => "tool",
            };
            for p in &e.message.content {
                lines.push(match p {
                    ContentPart::Text { text } => format!("- {who}: {}", cut(text)),
                    ContentPart::Image { .. } => format!("- {who}: [image]"),
                    ContentPart::ToolCall {
                        name, arguments, ..
                    } => {
                        format!("- called {name} {}", cut(&arguments.to_string()))
                    }
                    ContentPart::ToolResult {
                        call_id,
                        content,
                        is_error,
                    } => format!(
                        "- result {call_id}{}: {}",
                        if *is_error { " (error)" } else { "" },
                        cut(content)
                    ),
                });
            }
        }
        Ok(lines.join("\n"))
    }
}

/// Plans, summarises and applies. Returns `Ok(None)` when no compaction is
/// needed; on a summariser error nothing is changed.
pub fn compact(
    entries: &[Entry],
    settings: &CompactionSettings,
    counter: &dyn TokenCounter,
    summariser: &dyn Summariser,
) -> Result<Option<Compacted>, SummaryError> {
    compact_through(entries, 0, settings, counter, summariser)
}

/// [`compact`], with everything up to entry `through` summarised whatever
/// its size (see [`plan_compaction_through`]). When the history fits the
/// budget anyway and the summary would not be smaller than what it
/// replaces, nothing is changed.
pub fn compact_through(
    entries: &[Entry],
    through: usize,
    settings: &CompactionSettings,
    counter: &dyn TokenCounter,
    summariser: &dyn Summariser,
) -> Result<Option<Compacted>, SummaryError> {
    let Some(plan) = plan_compaction_through(entries, through, settings, counter) else {
        return Ok(None);
    };
    let picked: Vec<Entry> = plan.summarise.iter().map(|&i| entries[i].clone()).collect();
    let text = summariser.summarise(&picked)?;
    let done = apply_compaction(entries, &plan, &text);
    if plan.before_tokens <= settings.budget_tokens {
        let after = done
            .entries
            .iter()
            .map(|e| counter.count_message(&e.message).tokens)
            .fold(0, u32::saturating_add);
        if after >= plan.before_tokens {
            return Ok(None);
        }
    }
    Ok(Some(done))
}

#[cfg(test)]
#[path = "compact_tests.rs"]
mod tests;
