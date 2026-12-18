//! Tool-schema trimming.
//!
//! Tool schemas are sent on every request, so an employee with forty tools
//! pays for forty schemas on every turn. This module picks the subset a task
//! needs and adds one small tool through which the model can ask for the
//! rest, so nothing the employee may use becomes unreachable.

use aai_gateway::ToolSpec;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// The wire name of the "more tools" tool. Its id is `tools.more`, but
/// OpenAI- and Anthropic-style APIs accept only `[A-Za-z0-9_-]` in tool
/// names, so the dot becomes an underscore.
pub const MORE_TOOL_NAME: &str = "tools_more";

/// A tool the employee is allowed to use, with the groups it belongs to
/// (for example `git`, `files`, `browser`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToolEntry {
    pub spec: ToolSpec,
    #[serde(default)]
    pub groups: Vec<String>,
    /// Always sent (runtime tools such as progress recording).
    #[serde(default)]
    pub always: bool,
}

/// What a task is expected to need.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ToolNeeds {
    /// Groups the task declared.
    #[serde(default)]
    pub groups: Vec<String>,
    /// Tools called recently in this run, most recent first.
    #[serde(default)]
    pub recently_used: Vec<String>,
    /// Tools the model asked for through `tools_more`.
    #[serde(default)]
    pub requested: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ToolSelection {
    /// Tools to send, in the order given (callers sort them for caching).
    pub send: Vec<ToolSpec>,
    /// Names of allowed tools not sent this turn.
    pub held_back: Vec<String>,
    /// Present when anything was held back.
    pub more_tool: Option<ToolSpec>,
}

/// Picks the tools to send. `max_tools` caps the selection (0 = no cap);
/// `always` tools and explicitly requested ones are never dropped by the
/// cap. If there are no declared needs at all, everything is sent.
pub fn select_tools(available: &[ToolEntry], needs: &ToolNeeds, max_tools: usize) -> ToolSelection {
    let no_needs =
        needs.groups.is_empty() && needs.recently_used.is_empty() && needs.requested.is_empty();
    if no_needs {
        return ToolSelection {
            send: available.iter().map(|e| e.spec.clone()).collect(),
            held_back: Vec::new(),
            more_tool: None,
        };
    }
    let groups: BTreeSet<&str> = needs.groups.iter().map(String::as_str).collect();
    let mut chosen: Vec<&ToolEntry> = Vec::new();
    fn pick<'a>(e: &'a ToolEntry, chosen: &mut Vec<&'a ToolEntry>) {
        if !chosen.iter().any(|c| c.spec.name == e.spec.name) {
            chosen.push(e);
        }
    }
    let by_name = |n: &str| available.iter().find(|e| e.spec.name == n);

    // Mandatory first: always-on and explicitly requested.
    let mut chosen_tmp: Vec<&ToolEntry> = Vec::new();
    for e in available.iter().filter(|e| e.always) {
        pick(e, &mut chosen_tmp);
    }
    for n in &needs.requested {
        if let Some(e) = by_name(n) {
            pick(e, &mut chosen_tmp);
        }
    }
    let mandatory = chosen_tmp.len();
    chosen.extend(chosen_tmp);
    // Then recently used, then declared groups.
    for n in &needs.recently_used {
        if let Some(e) = by_name(n) {
            pick(e, &mut chosen);
        }
    }
    for e in available
        .iter()
        .filter(|e| e.groups.iter().any(|g| groups.contains(g.as_str())))
    {
        pick(e, &mut chosen);
    }
    if max_tools > 0 && chosen.len() > max_tools {
        chosen.truncate(max_tools.max(mandatory));
    }

    let sent: BTreeSet<&str> = chosen.iter().map(|e| e.spec.name.as_str()).collect();
    let held: Vec<&ToolEntry> = available
        .iter()
        .filter(|e| !sent.contains(e.spec.name.as_str()))
        .collect();
    let more_tool = (!held.is_empty()).then(|| more_tool_spec(&held));
    ToolSelection {
        send: chosen.iter().map(|e| e.spec.clone()).collect(),
        held_back: held.iter().map(|e| e.spec.name.clone()).collect(),
        more_tool,
    }
}

/// The `tools_more` definition, listing held-back tools by group and name
/// only (no schemas), so it stays small.
fn more_tool_spec(held: &[&ToolEntry]) -> ToolSpec {
    let mut by_group: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for e in held {
        if e.groups.is_empty() {
            by_group.entry("other").or_default().push(&e.spec.name);
        }
        for g in &e.groups {
            by_group.entry(g).or_default().push(&e.spec.name);
        }
    }
    let listing: Vec<String> = by_group
        .iter()
        .map(|(g, ns)| format!("{g}: {}", ns.join(", ")))
        .collect();
    ToolSpec {
        name: MORE_TOOL_NAME.into(),
        description: format!(
            "Load more of your allowed tools for the next turn. Not loaded now: {}.",
            listing.join("; ")
        ),
        input_schema: serde_json::json!({
            "type": "object",
            "properties": {
                "groups": {"type": "array", "items": {"type": "string"}},
                "names": {"type": "array", "items": {"type": "string"}}
            }
        }),
    }
}

/// Turns a `tools_more` call's arguments into names to add to
/// [`ToolNeeds::requested`]. Unknown names and groups are ignored: this
/// never grants a tool the employee was not already allowed.
pub fn resolve_more_request(available: &[ToolEntry], arguments: &serde_json::Value) -> Vec<String> {
    let list = |k: &str| -> Vec<String> {
        arguments
            .get(k)
            .and_then(|v| v.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|x| x.as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default()
    };
    let groups = list("groups");
    let names = list("names");
    available
        .iter()
        .filter(|e| names.contains(&e.spec.name) || e.groups.iter().any(|g| groups.contains(g)))
        .map(|e| e.spec.name.clone())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn entry(name: &str, groups: &[&str], always: bool) -> ToolEntry {
        ToolEntry {
            spec: ToolSpec {
                name: name.into(),
                description: String::new(),
                input_schema: json!({"type":"object"}),
            },
            groups: groups.iter().map(|s| s.to_string()).collect(),
            always,
        }
    }

    fn catalog() -> Vec<ToolEntry> {
        vec![
            entry("record_progress", &[], true),
            entry("git_status", &["git"], false),
            entry("git_commit", &["git"], false),
            entry("web_fetch", &["browser"], false),
            entry("file_read", &["files"], false),
        ]
    }

    fn names(s: &ToolSelection) -> Vec<&str> {
        s.send.iter().map(|t| t.name.as_str()).collect()
    }

    #[test]
    fn no_needs_sends_everything() {
        let s = select_tools(&catalog(), &ToolNeeds::default(), 2);
        assert_eq!(s.send.len(), 5);
        assert!(s.more_tool.is_none());
    }

    #[test]
    fn groups_and_recent_select_a_subset_with_a_way_back() {
        let needs = ToolNeeds {
            groups: vec!["git".into()],
            recently_used: vec!["file_read".into()],
            requested: vec![],
        };
        let s = select_tools(&catalog(), &needs, 0);
        assert_eq!(
            names(&s),
            ["record_progress", "file_read", "git_status", "git_commit"]
        );
        assert_eq!(s.held_back, ["web_fetch"]);
        let more = s.more_tool.unwrap();
        assert!(more.description.contains("browser: web_fetch"));
    }

    #[test]
    fn every_allowed_tool_is_sent_or_reachable() {
        let cat = catalog();
        for max in 0..6 {
            let needs = ToolNeeds {
                groups: vec!["files".into()],
                ..Default::default()
            };
            let s = select_tools(&cat, &needs, max);
            for e in &cat {
                let sent = s.send.iter().any(|t| t.name == e.spec.name);
                let held = s.held_back.contains(&e.spec.name);
                assert!(sent ^ held, "{} with max {max}", e.spec.name);
                if held {
                    assert!(
                        s.more_tool
                            .as_ref()
                            .unwrap()
                            .description
                            .contains(&e.spec.name)
                    );
                }
            }
            assert!(names(&s).contains(&"record_progress"));
        }
    }

    #[test]
    fn more_request_resolves_only_allowed_tools() {
        let got = resolve_more_request(
            &catalog(),
            &json!({"groups": ["browser"], "names": ["git_commit", "rm_rf"]}),
        );
        assert_eq!(got, ["git_commit", "web_fetch"]);
        assert!(resolve_more_request(&catalog(), &json!("junk")).is_empty());
    }
}
