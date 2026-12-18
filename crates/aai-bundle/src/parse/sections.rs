//! Checks of automation definitions, MCP server definitions and cycles.

use super::{Checker, truncate};
use crate::model::{FILL_PREFIX, McpTransportDef, REF_PREFIX, ValueDef, parse_marker};
use serde_json::Value;
use std::collections::{HashMap, HashSet};

impl Checker<'_> {
    pub(super) fn automation(
        &mut self,
        a: &crate::model::AutomationDef,
        fills: &HashSet<&str>,
        refs: &HashSet<&str>,
    ) {
        let w = format!("automation {}", a.key);
        self.short(&w, &a.name);
        if !a.spec.is_object() {
            self.problem(format!("{w}: the definition must be a JSON object"));
            return;
        }
        let size = serde_json::to_vec(&a.spec).map_or(usize::MAX, |v| v.len());
        if size > self.limits.max_automation_bytes {
            self.problem(format!(
                "{w} is {size} bytes; at most {}",
                self.limits.max_automation_bytes
            ));
            return;
        }
        let mut strings = Vec::new();
        if depth_and_strings(&a.spec, 0, self.limits.max_json_depth, &mut strings).is_none() {
            self.problem(format!(
                "{w} is nested more than {} levels deep",
                self.limits.max_json_depth
            ));
            return;
        }
        for s in strings {
            self.text(&w, s);
            if let Some(k) = parse_marker(s, FILL_PREFIX) {
                self.known(&w, k, fills);
            } else if let Some(k) = parse_marker(s, REF_PREFIX) {
                self.known(&w, k, refs);
            } else if s.contains(FILL_PREFIX) || s.contains(REF_PREFIX) {
                self.problem(format!("{w} contains a malformed placeholder"));
            }
        }
    }

    pub(super) fn mcp(
        &mut self,
        m: &crate::model::McpServerDef,
        fills: &HashSet<&str>,
        emps: &HashSet<&str>,
    ) {
        let w = format!("MCP server {}", m.key);
        self.short(&w, &m.name);
        for e in &m.employees {
            self.known(&w, e, emps);
        }
        let mut values: Vec<&ValueDef> = Vec::new();
        let mut fill_keys: Vec<&str> = Vec::new();
        match &m.transport {
            McpTransportDef::Stdio {
                command,
                args,
                env,
                working_dir,
            } => {
                if args.len() > self.limits.max_list_items || env.len() > self.limits.max_list_items
                {
                    self.problem(format!("{w} has too many arguments or variables"));
                    return;
                }
                values.push(command);
                values.extend(args.iter());
                for n in env {
                    self.short(&w, &n.name);
                    fill_keys.push(&n.fill);
                }
                fill_keys.extend(working_dir.as_deref());
            }
            McpTransportDef::Http {
                url,
                headers,
                bearer_token,
            } => {
                if headers.len() > self.limits.max_list_items {
                    self.problem(format!("{w} has too many headers"));
                    return;
                }
                values.push(url);
                for n in headers {
                    self.short(&w, &n.name);
                    fill_keys.push(&n.fill);
                }
                fill_keys.extend(bearer_token.as_deref());
            }
        }
        for v in values {
            match v {
                ValueDef::Text(t) => self.text(&w, t),
                ValueDef::Fill(k) => fill_keys.push(k),
                ValueDef::Prefixed { prefix, fill } => {
                    self.short(&w, prefix);
                    fill_keys.push(fill);
                }
            }
        }
        for k in fill_keys {
            self.known(&w, k, fills);
        }
    }

    pub(super) fn acyclic<'k>(
        &mut self,
        what: &str,
        edges: impl Iterator<Item = (&'k str, Option<&'k str>)>,
    ) {
        let parent: HashMap<&str, Option<&str>> = edges.collect();
        for start in parent.keys() {
            let mut seen = HashSet::new();
            let mut at = Some(*start);
            while let Some(k) = at {
                if !seen.insert(k) {
                    self.problem(format!(
                        "{what}s form a cycle through {:?}",
                        truncate(start)
                    ));
                    return;
                }
                at = parent.get(k).copied().flatten();
            }
        }
    }
}

/// Collect every string in `v`; `None` when deeper than `max`.
fn depth_and_strings<'v>(
    v: &'v Value,
    depth: usize,
    max: usize,
    out: &mut Vec<&'v str>,
) -> Option<()> {
    if depth > max {
        return None;
    }
    match v {
        Value::String(s) => out.push(s),
        Value::Array(items) => {
            for i in items {
                depth_and_strings(i, depth + 1, max, out)?;
            }
        }
        Value::Object(map) => {
            for (k, i) in map {
                out.push(k);
                depth_and_strings(i, depth + 1, max, out)?;
            }
        }
        _ => {}
    }
    Some(())
}
