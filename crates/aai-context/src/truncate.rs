//! Tool-output truncation.
//!
//! Large tool outputs are cut to a per-tool byte limit. Text keeps its head
//! and tail with a marker in the middle that says exactly how to fetch the
//! omitted bytes; JSON keeps every key and shortens long arrays and strings.
//! Cuts never split a UTF-8 character. The full output is the caller's to
//! keep (the runtime already stores tool results), so nothing is lost: the
//! model gets a handle to the rest.

use crate::fence::fence_untrusted;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// The wire name of the tool that reads omitted output (id `tools.fetch_output`).
pub const FETCH_TOOL_NAME: &str = "tools_fetch_output";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutputLimit {
    pub max_bytes: usize,
    /// Share of the kept bytes taken from the start, in percent (the rest
    /// comes from the end).
    pub head_percent: u8,
}

impl Default for OutputLimit {
    fn default() -> Self {
        Self {
            max_bytes: 16 * 1024,
            head_percent: 60,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct OutputLimits {
    #[serde(default)]
    pub default: OutputLimit,
    /// By tool name.
    #[serde(default)]
    pub per_tool: BTreeMap<String, OutputLimit>,
}

impl OutputLimits {
    pub fn for_tool(&self, tool: &str) -> OutputLimit {
        self.per_tool.get(tool).copied().unwrap_or(self.default)
    }
}

/// Where the omitted part starts in the stored output.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FetchHandle {
    /// The tool call id the output belongs to.
    pub id: String,
    pub offset: usize,
    pub total_bytes: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Truncated {
    pub text: String,
    pub original_bytes: usize,
    /// Present when anything was cut.
    pub handle: Option<FetchHandle>,
    /// The JSON shape-preserving trim was used.
    pub structured: bool,
}

/// Largest char boundary at or below `i`.
pub fn floor_boundary(s: &str, i: usize) -> usize {
    let mut i = i.min(s.len());
    while !s.is_char_boundary(i) {
        i -= 1;
    }
    i
}

/// Smallest char boundary at or above `i`.
pub fn ceil_boundary(s: &str, i: usize) -> usize {
    let mut i = i.min(s.len());
    while !s.is_char_boundary(i) {
        i += 1;
    }
    i
}

fn marker(id: &str, from: usize, to: usize, total: usize) -> String {
    format!(
        "\n[... {} bytes omitted (bytes {from}..{to} of {total}). To read them call {FETCH_TOOL_NAME} with id \"{id}\" and offset {from}. ...]\n",
        to - from
    )
}

pub fn truncate_output(tool: &str, id: &str, content: &str, limits: &OutputLimits) -> Truncated {
    let limit = limits.for_tool(tool);
    let total = content.len();
    if total <= limit.max_bytes {
        return Truncated {
            text: content.to_owned(),
            original_bytes: total,
            handle: None,
            structured: false,
        };
    }
    if let Some(t) = trim_json(id, content, limit.max_bytes) {
        return t;
    }
    truncate_text(id, content, limit)
}

fn truncate_text(id: &str, content: &str, limit: OutputLimit) -> Truncated {
    let total = content.len();
    // Worst-case marker: every number as wide as `total`.
    // (`from` appears twice and is 0 in the template.) If `max_bytes` is
    // smaller than the marker, the result is the marker alone.
    let reserve = marker(id, 0, total, total).len() + 2 * total.to_string().len();
    let budget = limit.max_bytes.saturating_sub(reserve);
    let head_share = usize::from(limit.head_percent.min(100));
    let head = floor_boundary(content, budget * head_share / 100);
    let tail_len = budget - head;
    let tail_start = ceil_boundary(content, total - tail_len).max(head);
    let mut text = String::with_capacity(limit.max_bytes);
    text.push_str(&content[..head]);
    text.push_str(&marker(id, head, tail_start, total));
    text.push_str(&content[tail_start..]);
    Truncated {
        text,
        original_bytes: total,
        handle: Some(FetchHandle {
            id: id.to_owned(),
            offset: head,
            total_bytes: total,
        }),
        structured: false,
    }
}

fn shrink(v: &serde_json::Value, items: usize, chars: usize) -> serde_json::Value {
    use serde_json::Value;
    match v {
        Value::Array(a) if a.len() > items => {
            let mut out: Vec<Value> = a[..items].iter().map(|x| shrink(x, items, chars)).collect();
            out.push(Value::String(format!(
                "[... {} more items]",
                a.len() - items
            )));
            Value::Array(out)
        }
        Value::Array(a) => Value::Array(a.iter().map(|x| shrink(x, items, chars)).collect()),
        Value::Object(m) => Value::Object(
            m.iter()
                .map(|(k, x)| (k.clone(), shrink(x, items, chars)))
                .collect(),
        ),
        Value::String(s) if s.len() > chars => {
            let cut = floor_boundary(s, chars);
            Value::String(format!("{}...[+{} bytes]", &s[..cut], s.len() - cut))
        }
        other => other.clone(),
    }
}

/// Keeps every key; shortens arrays and strings until the result fits.
/// `None` when the content is not JSON or cannot be made to fit.
fn trim_json(id: &str, content: &str, max_bytes: usize) -> Option<Truncated> {
    let first = content.trim_start().chars().next()?;
    if first != '{' && first != '[' {
        return None;
    }
    let v: serde_json::Value = serde_json::from_str(content).ok()?;
    let note_len = 160 + id.len();
    let budget = max_bytes.checked_sub(note_len)?;
    let (mut items, mut chars) = (32usize, 2048usize);
    loop {
        let s = shrink(&v, items, chars).to_string();
        if s.len() <= budget {
            let text = format!(
                "{s}\n[JSON shortened from {} bytes: long arrays and strings cut. Full output: call {FETCH_TOOL_NAME} with id \"{id}\" and offset 0.]",
                content.len()
            );
            return Some(Truncated {
                text,
                original_bytes: content.len(),
                handle: Some(FetchHandle {
                    id: id.to_owned(),
                    offset: 0,
                    total_bytes: content.len(),
                }),
                structured: true,
            });
        }
        if items <= 1 && chars <= 16 {
            return None;
        }
        items = (items / 2).max(1);
        chars = (chars / 2).max(16);
    }
}

/// One page of a stored output, for the fetch tool. `offset` is moved down
/// to a char boundary; `next_offset` is `None` at the end.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Slice {
    /// What to send to the model: the page fenced as untrusted data (fake
    /// fences inside defused), followed by a paging note outside the fence.
    pub text: String,
    /// The page exactly as stored. Not for the model: send [`Slice::text`].
    pub raw: String,
    pub offset: usize,
    pub next_offset: Option<usize>,
}

/// A page of the stored output of tool call `id`, starting at `offset`.
pub fn fetch_slice(id: &str, content: &str, offset: usize, max_bytes: usize) -> Slice {
    let start = floor_boundary(content, offset);
    let mut end = floor_boundary(content, start.saturating_add(max_bytes));
    if end == start && start < content.len() {
        end = ceil_boundary(content, start + 1); // always make progress
    }
    let raw = content[start..end].to_owned();
    let next_offset = (end < content.len()).then_some(end);
    let note = match next_offset {
        Some(n) => format!(
            "[Bytes {start}..{end} of {}. To read more call {FETCH_TOOL_NAME} with id \"{id}\" and offset {n}.]",
            content.len()
        ),
        None => format!(
            "[Bytes {start}..{end} of {}. End of output.]",
            content.len()
        ),
    };
    let text = format!(
        "{}\n{note}",
        fence_untrusted(&format!("stored output of tool call \"{id}\""), &raw)
    );
    Slice {
        text,
        raw,
        offset: start,
        next_offset,
    }
}

#[cfg(test)]
#[path = "truncate_tests.rs"]
mod tests;
