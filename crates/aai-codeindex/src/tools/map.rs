//! `code.map` and `code.symbols`.

use super::{
    CodeTools, MAX_OUTPUT_BYTES, blocking, cap, describe, opt_bool, opt_str, opt_usize, resolve,
};
use crate::query::{SymbolQuery, format_hit, search_symbols};
use crate::repomap::{RepoMapOptions, build_repo_map};
use crate::symbols::SymbolKind;
use aai_tools::{Tool, ToolContext, ToolDescriptor, ToolError, ToolOutput};
use async_trait::async_trait;
use serde_json::{Value, json};
use std::time::Duration;

const DEFAULT_LIMIT: usize = 50;
const MAX_LIMIT: usize = 500;

pub struct CodeMap {
    descriptor: ToolDescriptor,
    shared: CodeTools,
}

impl CodeMap {
    pub fn new(shared: CodeTools) -> Self {
        let descriptor = describe(
            "code.map",
            "Repository map",
            "A compact overview of the project: Cargo workspace members, every package \
             (Rust crates, npm packages, .NET projects, FiveM resources, Python projects) with its \
             purpose and main public items, and file counts by language per folder. Start here on \
             an unfamiliar repository instead of listing or reading files.",
            json!({
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "max_bytes": {"type": "integer", "minimum": 1024, "maximum": MAX_OUTPUT_BYTES, "description": "Size cap of the map (default 12288)."},
                    "folder_depth": {"type": "integer", "minimum": 1, "maximum": 4, "description": "Folder depth for the per-folder counts (default 2)."}
                }
            }),
            "The repository map as text.",
            Duration::from_secs(180),
        );
        Self { descriptor, shared }
    }
}

#[async_trait]
impl Tool for CodeMap {
    fn descriptor(&self) -> &ToolDescriptor {
        &self.descriptor
    }

    async fn execute(&self, ctx: &ToolContext, args: Value) -> Result<ToolOutput, ToolError> {
        let root = self.shared.worktree(ctx)?;
        let defaults = RepoMapOptions::default();
        let options = RepoMapOptions {
            max_bytes: opt_usize(&args, "max_bytes", defaults.max_bytes, MAX_OUTPUT_BYTES),
            folder_depth: opt_usize(&args, "folder_depth", defaults.folder_depth, 4).max(1),
            ..defaults
        };
        let shared = self.shared.clone();
        blocking(move || {
            shared.with_index(&root, |index, stats| {
                let map = build_repo_map(&root, index, options);
                ToolOutput::text(map.text.clone())
                    .with_data(json!({
                        "packages": map.packages.len(),
                        "workspace_members": map.workspace_members,
                        "refresh": stats,
                    }))
                    .untrusted()
                    .truncated(map.truncated)
            })
        })
        .await
    }
}

pub struct CodeSymbols {
    descriptor: ToolDescriptor,
    shared: CodeTools,
}

impl CodeSymbols {
    pub fn new(shared: CodeTools) -> Self {
        let kinds: Vec<&str> = SymbolKind::ALL.iter().map(|k| k.as_str()).collect();
        let descriptor = describe(
            "code.symbols",
            "Find symbols",
            "Find declarations (functions, types, modules, Lua events/exports/commands, ...) by name \
             and/or kind across the project. Name matching is case-insensitive: exact names and \
             last segments (`deposit` finds `Bank.deposit`) first, then prefixes, then substrings. \
             Results are approximate (line patterns, not a parser) and give path:line, so read only \
             the lines you need with code.read_range.",
            json!({
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "query": {"type": "string", "maxLength": 200, "description": "Name or part of a name."},
                    "kind": {"type": "string", "enum": kinds, "description": "Only this kind (fn/function/method/local_function match each other)."},
                    "path": {"type": "string", "minLength": 1, "maxLength": 1000, "description": "Only under this directory or in this file."},
                    "exact": {"type": "boolean", "description": "Only exact (case-insensitive) name matches. Default false."},
                    "offset": {"type": "integer", "minimum": 0, "description": "Results to skip (paging)."},
                    "limit": {"type": "integer", "minimum": 1, "maximum": MAX_LIMIT, "description": "Results per page (default 50)."}
                }
            }),
            "One symbol per line: path:line kind name (in container) | signature line.",
            Duration::from_secs(180),
        );
        Self { descriptor, shared }
    }
}

#[async_trait]
impl Tool for CodeSymbols {
    fn descriptor(&self) -> &ToolDescriptor {
        &self.descriptor
    }

    async fn execute(&self, ctx: &ToolContext, args: Value) -> Result<ToolOutput, ToolError> {
        let root = self.shared.worktree(ctx)?;
        let kind = match opt_str(&args, "kind") {
            Some(k) => Some(
                SymbolKind::parse(k)
                    .ok_or_else(|| ToolError::InvalidArguments(format!("unknown kind {k:?}")))?,
            ),
            None => None,
        };
        let path_prefix = match opt_str(&args, "path") {
            Some(p) => Some(resolve(ctx, p)?.rel().to_string()),
            None => None,
        };
        let query = SymbolQuery {
            name: opt_str(&args, "query").map(str::to_string),
            kind,
            path_prefix,
            exact: opt_bool(&args, "exact", false),
        };
        if query.name.is_none() && query.kind.is_none() && query.path_prefix.is_none() {
            return Err(ToolError::InvalidArguments(
                "give at least one of query, kind or path (use code.map for an overview)".into(),
            ));
        }
        let offset = opt_usize(&args, "offset", 0, usize::MAX);
        let limit = opt_usize(&args, "limit", DEFAULT_LIMIT, MAX_LIMIT).max(1);
        let shared = self.shared.clone();
        blocking(move || {
            shared.with_index(&root, |index, stats| {
                let hits = search_symbols(index, &query);
                let total = hits.len();
                let page: Vec<String> = hits
                    .iter()
                    .skip(offset)
                    .take(limit)
                    .map(|h| format_hit(h.path, h.symbol))
                    .collect();
                let shown_to = offset + page.len();
                let mut text = if total == 0 {
                    "no matching symbols".to_string()
                } else if page.is_empty() {
                    format!("{total} matches; offset {offset} is past the end")
                } else {
                    let mut t = format!("{total} matches; showing {}-{shown_to}", offset + 1);
                    if shown_to < total {
                        t.push_str(&format!(" (next page: offset {shown_to})"));
                    }
                    t.push('\n');
                    t.push_str(&page.join("\n"));
                    t
                };
                let cut = cap(&mut text, MAX_OUTPUT_BYTES, "use a smaller limit");
                ToolOutput::text(text)
                    .with_data(json!({
                        "total": total,
                        "offset": offset,
                        "returned": page.len(),
                        "refresh": stats,
                    }))
                    .untrusted()
                    .truncated(cut)
            })
        })
        .await
    }
}
