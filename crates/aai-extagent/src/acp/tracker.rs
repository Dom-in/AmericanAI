//! What the agent has said about its tool calls. A permission request often
//! names only the call's id, so the details a person must see come from the
//! earlier `session/update` messages.

use serde_json::{Map, Value};
use std::collections::HashMap;

/// Fields a person sees and decides on.
const FIELDS: &[&str] = &["title", "name", "kind", "rawInput", "locations", "content"];

/// Fields that say what will happen. A change of these while a person is
/// deciding makes the question out of date.
const MEANING: &[&str] = &["kind", "rawInput", "locations", "content"];

const MAX_CALLS: usize = 512;
/// Bytes of details kept over all open calls.
const MAX_BYTES: usize = 16 * 1024 * 1024;

struct Call {
    fields: Map<String, Value>,
    bytes: usize,
    /// Some details did not fit and were dropped, so the call cannot be shown in full.
    incomplete: bool,
}

#[derive(Default)]
pub(super) struct Tracker {
    calls: HashMap<String, Call>,
    bytes: usize,
    /// Calls that could not even be listed.
    overflowed: bool,
}

/// The call's details as known now.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Known {
    Full(Map<String, Value>),
    /// Details were dropped: never ask a person about half a call.
    Incomplete,
}

impl Tracker {
    /// Apply a `tool_call` or `tool_call_update`. Returns the call's id when
    /// what it will do changed.
    pub(super) fn update(&mut self, update: &Value) -> Option<String> {
        let id = update.get("toolCallId")?.as_str()?.to_string();
        if matches!(
            update.get("status").and_then(Value::as_str),
            Some("completed" | "failed")
        ) {
            if let Some(gone) = self.calls.remove(&id) {
                self.bytes -= gone.bytes;
            }
            return None;
        }
        if !self.calls.contains_key(&id) && self.calls.len() >= MAX_CALLS {
            self.overflowed = true;
            return None;
        }
        let call = self.calls.entry(id.clone()).or_insert_with(|| Call {
            fields: Map::new(),
            bytes: 0,
            incomplete: false,
        });
        let before = meaning(&call.fields);
        overlay(&mut call.fields, update);
        let size = serde_json::to_string(&call.fields).map_or(usize::MAX, |s| s.len());
        let others = self.bytes - call.bytes;
        if size > MAX_BYTES - others.min(MAX_BYTES) {
            call.fields.clear();
            call.incomplete = true;
            call.bytes = 0;
            self.bytes = others;
            return Some(id);
        }
        call.bytes = size;
        self.bytes = others + size;
        (before != meaning(&call.fields)).then_some(id)
    }

    /// The details for a permission request: what is known, plus what the
    /// request itself says.
    pub(super) fn describe(&self, id: &str, request: &Value) -> Known {
        let mut fields = match self.calls.get(id) {
            Some(c) if c.incomplete => return Known::Incomplete,
            Some(c) => c.fields.clone(),
            None if self.overflowed => return Known::Incomplete,
            None => Map::new(),
        };
        overlay(&mut fields, request);
        Known::Full(fields)
    }
}

/// Omitted and `null` fields leave the earlier value (ACP tool call updates).
fn overlay(fields: &mut Map<String, Value>, update: &Value) {
    for f in FIELDS {
        if let Some(v) = update.get(*f).filter(|v| !v.is_null()) {
            fields.insert((*f).to_string(), v.clone());
        }
    }
}

fn meaning(fields: &Map<String, Value>) -> Vec<Option<Value>> {
    MEANING.iter().map(|f| fields.get(*f).cloned()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn updates_merge_and_only_a_change_of_meaning_is_reported() {
        let mut t = Tracker::default();
        let first = json!({ "toolCallId": "c", "title": "Run", "kind": "execute",
                            "rawInput": { "command": "ls" } });
        assert_eq!(t.update(&first).as_deref(), Some("c"));
        assert_eq!(
            t.update(&json!({ "toolCallId": "c", "status": "in_progress", "rawInput": null })),
            None
        );
        let Known::Full(f) = t.describe("c", &json!({ "toolCallId": "c", "title": "Run it" }))
        else {
            panic!("known in full");
        };
        assert_eq!(f["title"], "Run it");
        assert_eq!(f["rawInput"]["command"], "ls");
        assert_eq!(
            t.update(&json!({ "toolCallId": "c", "rawInput": { "command": "rm -rf x" } }))
                .as_deref(),
            Some("c")
        );
        t.update(&json!({ "toolCallId": "c", "status": "completed" }));
        assert_eq!(t.bytes, 0);
        assert_eq!(t.describe("c", &json!({})), Known::Full(Map::new()));
    }

    #[test]
    fn a_call_too_large_to_keep_is_never_described() {
        let mut t = Tracker::default();
        let big = "x".repeat(MAX_BYTES + 1);
        t.update(&json!({ "toolCallId": "c", "rawInput": big }));
        assert_eq!(
            t.describe("c", &json!({ "kind": "read" })),
            Known::Incomplete
        );
    }
}
