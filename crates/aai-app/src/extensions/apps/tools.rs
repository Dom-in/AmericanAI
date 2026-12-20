//! What a connected app's tools can do, and noticing when the server adds
//! tools that write.
//!
//! The judgement that counts is the owner's (`ToolPolicy::side_effect`). Until
//! the owner has judged a tool, the server's own annotations are shown as its
//! claim, and a tool with no claim at all is treated as one that writes.
//!
//! This is a second, visible layer. Underneath, `aai-mcp` already keeps every
//! newly listed tool disabled until the owner approves its definition, and
//! withdraws the employees' approval of the server as soon as its tool list
//! changes (`WorkforceState::ToolListChanged`).

use aai_mcp::{McpToolInfo, SideEffectClass};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolAccess {
    Read,
    Write,
    Destructive,
    /// Neither the owner nor the server said: treated as writing.
    Unknown,
}

impl ToolAccess {
    pub fn writes(self) -> bool {
        !matches!(self, Self::Read)
    }
}

/// Who said what a tool does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AccessSource {
    /// The owner's policy for the tool.
    Owner,
    /// The server's annotations: untrusted.
    ServerClaim,
    Nobody,
}

/// One tool of a connected app, for display.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AppTool {
    pub name: String,
    /// Server-supplied, sanitised, untrusted.
    pub title: Option<String>,
    pub access: ToolAccess,
    pub access_source: AccessSource,
    pub enabled: bool,
    pub requires_approval: bool,
    pub approval: aai_mcp::ApprovalState,
}

pub fn classify(tool: &McpToolInfo) -> (ToolAccess, AccessSource) {
    match tool.policy.side_effect {
        SideEffectClass::ReadOnly => (ToolAccess::Read, AccessSource::Owner),
        SideEffectClass::LocalWrite | SideEffectClass::ExternalWrite => {
            (ToolAccess::Write, AccessSource::Owner)
        }
        SideEffectClass::Destructive => (ToolAccess::Destructive, AccessSource::Owner),
        SideEffectClass::Unknown => match (tool.hints.destructive, tool.hints.read_only) {
            (Some(true), _) => (ToolAccess::Destructive, AccessSource::ServerClaim),
            (_, Some(true)) => (ToolAccess::Read, AccessSource::ServerClaim),
            (_, Some(false)) => (ToolAccess::Write, AccessSource::ServerClaim),
            _ => (ToolAccess::Unknown, AccessSource::Nobody),
        },
    }
}

pub fn app_tools(tools: &[McpToolInfo]) -> Vec<AppTool> {
    tools
        .iter()
        .filter(|t| t.present)
        .map(|t| {
            let (access, access_source) = classify(t);
            AppTool {
                name: t.name.clone(),
                title: t.title.clone(),
                access,
                access_source,
                enabled: t.policy.enabled,
                requires_approval: t.policy.requires_approval,
                approval: t.approval,
            }
        })
        .collect()
}

/// The tool list the owner last looked at, by name.
pub type ReviewedTools = BTreeMap<String, ToolAccess>;

pub fn snapshot(tools: &[AppTool]) -> ReviewedTools {
    tools.iter().map(|t| (t.name.clone(), t.access)).collect()
}

/// Tools that write (or may) and that the owner has not seen: new ones, and
/// ones that were read-only when reviewed and are not any more.
pub fn added_write_tools(reviewed: &ReviewedTools, current: &[AppTool]) -> Vec<String> {
    current
        .iter()
        .filter(|t| t.access.writes())
        .filter(|t| !reviewed.get(&t.name).is_some_and(|seen| seen.writes()))
        .map(|t| t.name.clone())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use aai_mcp::ApprovalState;

    fn tool(name: &str, access: ToolAccess) -> AppTool {
        AppTool {
            name: name.into(),
            title: None,
            access,
            access_source: AccessSource::ServerClaim,
            enabled: false,
            requires_approval: true,
            approval: ApprovalState::PendingReview,
        }
    }

    #[test]
    fn a_new_write_tool_needs_another_look_and_a_new_read_tool_does_not() {
        let first = vec![
            tool("search", ToolAccess::Read),
            tool("create", ToolAccess::Write),
        ];
        let reviewed = snapshot(&first);
        assert!(added_write_tools(&reviewed, &first).is_empty());

        let mut later = first.clone();
        later.push(tool("list_more", ToolAccess::Read));
        assert!(added_write_tools(&reviewed, &later).is_empty());

        later.push(tool("delete_all", ToolAccess::Destructive));
        later.push(tool("mystery", ToolAccess::Unknown));
        assert_eq!(
            added_write_tools(&reviewed, &later),
            vec!["delete_all".to_string(), "mystery".to_string()]
        );
    }

    #[test]
    fn a_read_tool_that_starts_writing_is_flagged() {
        let reviewed = snapshot(&[tool("search", ToolAccess::Read)]);
        let now = vec![tool("search", ToolAccess::Write)];
        assert_eq!(
            added_write_tools(&reviewed, &now),
            vec!["search".to_string()]
        );
    }
}
