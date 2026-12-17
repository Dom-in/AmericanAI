//! `fs.search`: text or regex search across the workspace.
//!
//! id `fs.search`, permission `fs.search`, risk Low, effect Read. Skips
//! ignored directories (see [`super::ignore`]), links, binary and oversized
//! files, and sensitive files unless the caller also holds `fs.sensitive`.

use super::fs::{MAX_FILE_BYTES, looks_binary};
use super::ignore::{EntryKind, IgnoreRules, glob_match, walk};
use super::{blocking, describe, opt_bool, opt_str, opt_u64, str_arg};
use crate::context::ToolContext;
use crate::descriptor::{Effect, ExecEnvironment, ToolDescriptor, perm};
use crate::error::ToolError;
use crate::output::ToolOutput;
use crate::tool::{CallAssessment, Tool};
use crate::workspace::{Access, sensitive_reason};
use aai_core::RiskLevel;
use async_trait::async_trait;
use regex::RegexBuilder;
use serde_json::{Value, json};
use std::ops::ControlFlow;
use std::time::{Duration, Instant};

const DEFAULT_RESULTS: u64 = 100;
const MAX_RESULTS: u64 = 1000;
/// Files larger than this are skipped by search (still readable with fs.read).
const MAX_SEARCH_FILE_BYTES: u64 = 2 * 1024 * 1024;
const MAX_LINE_CHARS: usize = 300;

pub struct SearchFiles {
    descriptor: ToolDescriptor,
}

impl SearchFiles {
    pub fn new() -> Self {
        let descriptor = describe(
            "fs.search",
            "Search files",
            "Search file contents in the project workspace for literal text or a regular expression. \
             Skips .git, target, node_modules, .gitignore'd paths and binary files.",
            json!({
                "type": "object",
                "required": ["query"],
                "additionalProperties": false,
                "properties": {
                    "query": {"type": "string", "minLength": 1, "maxLength": 1000, "description": "Text or regex to find."},
                    "regex": {"type": "boolean", "description": "Treat query as a regular expression (default false: literal text)."},
                    "case_sensitive": {"type": "boolean", "description": "Default true."},
                    "path": {"type": "string", "minLength": 1, "description": "Workspace-relative directory or file to search (default: whole workspace)."},
                    "file_glob": {"type": "string", "minLength": 1, "description": "Only search files matching this glob, e.g. *.rs or src/**/*.ts."},
                    "max_results": {"type": "integer", "minimum": 1, "maximum": MAX_RESULTS, "description": "Cap on matching lines (default 100)."}
                }
            }),
            "Matching lines as path:line: text.",
            perm::FS_SEARCH,
            ExecEnvironment::Workspace,
            Duration::from_secs(60),
            RiskLevel::Low,
            Effect::Read,
        );
        Self { descriptor }
    }
}

impl Default for SearchFiles {
    fn default() -> Self {
        Self::new()
    }
}

fn build_regex(args: &Value) -> Result<regex::Regex, ToolError> {
    let query = str_arg(args, "query")?;
    let pattern = if opt_bool(args, "regex", false) {
        query.to_string()
    } else {
        regex::escape(query)
    };
    RegexBuilder::new(&pattern)
        .case_insensitive(!opt_bool(args, "case_sensitive", true))
        .size_limit(1024 * 1024)
        .build()
        .map_err(|e| ToolError::InvalidArguments(format!("invalid regular expression: {e}")))
}

#[async_trait]
impl Tool for SearchFiles {
    fn descriptor(&self) -> &ToolDescriptor {
        &self.descriptor
    }

    fn assess(&self, ctx: &ToolContext, args: &Value) -> Result<CallAssessment, ToolError> {
        let start = ctx.workspace.resolve_checked(
            opt_str(args, "path").unwrap_or("."),
            Access::Read,
            &ctx.permissions,
        )?;
        build_regex(args)?;
        Ok(CallAssessment {
            risk: self.descriptor.risk,
            extra_permissions: Vec::new(),
            summary: format!("search {}", start.display()),
        })
    }

    async fn execute(&self, ctx: &ToolContext, args: Value) -> Result<ToolOutput, ToolError> {
        let start = ctx.workspace.resolve_checked(
            opt_str(&args, "path").unwrap_or("."),
            Access::Read,
            &ctx.permissions,
        )?;
        let regex = build_regex(&args)?;
        let file_glob = opt_str(&args, "file_glob").map(str::to_string);
        let max_results = opt_u64(&args, "max_results")
            .unwrap_or(DEFAULT_RESULTS)
            .min(MAX_RESULTS) as usize;
        let may_read_sensitive = ctx.has_permission(perm::FS_SENSITIVE);
        let workspace = ctx.workspace.clone();
        let deadline = Instant::now()
            + self
                .descriptor
                .timeout
                .saturating_sub(Duration::from_secs(3));

        blocking(move || {
            let mut matches: Vec<Value> = Vec::new();
            let mut lines: Vec<String> = Vec::new();
            let mut files_searched = 0u64;
            let mut files_skipped = 0u64;
            let mut truncated = false;

            let mut search_file =
                |abs: &std::path::Path, rel: &str, size: u64| -> ControlFlow<()> {
                    if let Some(glob) = &file_glob {
                        let base = rel.rsplit('/').next().unwrap_or(rel);
                        if !glob_match(glob, rel) && !glob_match(glob, base) {
                            return ControlFlow::Continue(());
                        }
                    }
                    if (!may_read_sensitive && sensitive_reason(rel).is_some())
                        || size > MAX_SEARCH_FILE_BYTES.min(MAX_FILE_BYTES)
                    {
                        files_skipped += 1;
                        return ControlFlow::Continue(());
                    }
                    let bytes = match std::fs::read(abs) {
                        Ok(b) => b,
                        Err(_) => {
                            // Locked or vanished mid-walk: counted and reported, not fatal.
                            files_skipped += 1;
                            return ControlFlow::Continue(());
                        }
                    };
                    if looks_binary(&bytes) {
                        files_skipped += 1;
                        return ControlFlow::Continue(());
                    }
                    files_searched += 1;
                    let text = String::from_utf8_lossy(&bytes);
                    for (index, line) in text.lines().enumerate() {
                        if !regex.is_match(line) {
                            continue;
                        }
                        if matches.len() >= max_results {
                            truncated = true;
                            return ControlFlow::Break(());
                        }
                        let shown: String = line.trim_end().chars().take(MAX_LINE_CHARS).collect();
                        lines.push(format!("{rel}:{}: {shown}", index + 1));
                        matches.push(json!({"path": rel, "line": index + 1, "text": shown}));
                    }
                    if Instant::now() > deadline {
                        truncated = true;
                        return ControlFlow::Break(());
                    }
                    ControlFlow::Continue(())
                };

            let mut unreadable = Vec::new();
            if start.abs().is_file() {
                let size = std::fs::metadata(start.abs())
                    .map_err(|e| ToolError::io(format!("inspecting {}", start.display()), e))?
                    .len();
                // An explicitly named sensitive file was already permission-checked by resolve_checked.
                let _ = search_file(start.abs(), start.rel(), size);
            } else if start.abs().is_dir() {
                let rules = IgnoreRules::load(workspace.root())?;
                unreadable = walk(&workspace, &start, &rules, true, &mut |entry| {
                    if entry.kind != EntryKind::File {
                        return ControlFlow::Continue(());
                    }
                    search_file(&entry.abs, &entry.rel, entry.size)
                })?;
            } else {
                return Err(ToolError::Execution(format!(
                    "{} does not exist",
                    start.display()
                )));
            }

            let mut content = if lines.is_empty() {
                "no matches".to_string()
            } else {
                lines.join("\n")
            };
            if truncated {
                content.push_str(&format!(
                    "\n[... search stopped early after {} matches; narrow the query or path ...]",
                    matches.len()
                ));
            }
            Ok(ToolOutput::text(content)
                .with_data(json!({
                    "matches": matches,
                    "files_searched": files_searched,
                    "files_skipped": files_skipped,
                    "unreadable": unreadable,
                    "truncated": truncated,
                }))
                .untrusted()
                .truncated(truncated))
        })
        .await
    }
}
