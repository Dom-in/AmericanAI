//! Outgoing text a person may change on the approval card.
//!
//! A tool names the arguments that are words for other people to read
//! ([`crate::Tool::outgoing_text`]): a pull request description, a comment, a
//! message. Only those can be edited. Where the text goes (repository,
//! recipient, channel, labels) is never editable: changing that is a
//! different action, which the employee has to ask for again.

use crate::error::ToolError;
use crate::tool::Tool;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

/// One piece of outgoing text in a held call.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DraftField {
    /// The argument's name.
    pub name: String,
    pub text: String,
}

/// The editable text in `args`: the tool's outgoing-text arguments that are
/// present and are strings, in the tool's order. Empty for most tools.
pub fn draft_fields(tool: &dyn Tool, args: &Value) -> Vec<DraftField> {
    tool.outgoing_text()
        .into_iter()
        .filter_map(|name| {
            let text = args.get(&name)?.as_str()?.to_string();
            Some(DraftField { name, text })
        })
        .collect()
}

/// `args` with the given texts in place, and the names of those that really
/// changed. Refuses a name that is not editable text of this call, blank
/// text, and an edit that changes nothing.
pub fn apply_draft(
    tool: &dyn Tool,
    args: &Value,
    texts: &BTreeMap<String, String>,
) -> Result<(Value, Vec<String>), ToolError> {
    let editable = draft_fields(tool, args);
    let mut edited = args.clone();
    let mut changed = Vec::new();
    for (name, text) in texts {
        let Some(field) = editable.iter().find(|f| f.name == *name) else {
            return Err(ToolError::InvalidArguments(format!(
                "`{name}` is not text that can be edited in this request"
            )));
        };
        if field.text == *text {
            continue;
        }
        if text.trim().is_empty() {
            return Err(ToolError::InvalidArguments(format!(
                "`{name}` cannot be empty; deny the request if nothing should be sent"
            )));
        }
        edited[name.as_str()] = Value::String(text.clone());
        changed.push(name.clone());
    }
    if changed.is_empty() {
        return Err(ToolError::InvalidArguments(
            "the text was not changed; allow the request as it is".into(),
        ));
    }
    Ok((edited, changed))
}
