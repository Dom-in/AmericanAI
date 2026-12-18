//! `code.outline`, `code.grep` and `code.read_range`.

use super::{
    CodeTools, MAX_OUTPUT_BYTES, blocking, cap, describe, opt_bool, opt_str, opt_usize, resolve,
    str_arg,
};
use crate::lang::{Lang, looks_binary};
use crate::query::{GrepQuery, MAX_LINE_CHARS, grep};
use crate::symbols::extract;
use aai_tools::{Tool, ToolContext, ToolDescriptor, ToolError, ToolOutput};
use async_trait::async_trait;
use regex::RegexBuilder;
use serde_json::{Value, json};
use std::io::{BufRead, BufReader};
use std::time::Duration;

/// Largest file `code.outline` parses.
const OUTLINE_MAX_BYTES: u64 = 8 * 1024 * 1024;
/// Most lines one `code.read_range` call returns.
pub const MAX_RANGE_LINES: usize = 400;

fn regular_file(path: &aai_tools::ResolvedPath) -> Result<u64, ToolError> {
    let meta = std::fs::metadata(path.abs()).map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => ToolError::NotFound {
            entity: "file",
            id: path.display().to_string(),
        },
        _ => ToolError::Io(format!("{}: {e}", path.display())),
    })?;
    if !meta.is_file() {
        return Err(ToolError::InvalidArguments(format!(
            "{} is not a file",
            path.display()
        )));
    }
    Ok(meta.len())
}

pub struct CodeOutline {
    descriptor: ToolDescriptor,
    shared: CodeTools,
}

impl CodeOutline {
    pub fn new(shared: CodeTools) -> Self {
        let descriptor = describe(
            "code.outline",
            "File outline",
            "The declarations of one source file with their line numbers, nested by \
             impl/class/module. Use it before reading a large file, then read only the lines you \
             need with code.read_range. Approximate (line patterns, not a parser). Supports Rust, \
             Lua, C#, JavaScript/TypeScript, Python and PowerShell.",
            json!({
                "type": "object",
                "required": ["path"],
                "additionalProperties": false,
                "properties": {
                    "path": {"type": "string", "minLength": 1, "maxLength": 1000, "description": "Workspace-relative file path."}
                }
            }),
            "line kind name | signature, one per line, indented by nesting.",
            Duration::from_secs(30),
        );
        Self { descriptor, shared }
    }
}

#[async_trait]
impl Tool for CodeOutline {
    fn descriptor(&self) -> &ToolDescriptor {
        &self.descriptor
    }

    async fn execute(&self, ctx: &ToolContext, args: Value) -> Result<ToolOutput, ToolError> {
        self.shared.worktree(ctx)?;
        let path = resolve(ctx, str_arg(&args, "path")?)?;
        blocking(move || {
            let size = regular_file(&path)?;
            if size > OUTLINE_MAX_BYTES {
                return Err(ToolError::Execution(format!(
                    "{} is {size} bytes; outlines are limited to {OUTLINE_MAX_BYTES} bytes (use code.grep)",
                    path.display()
                )));
            }
            let bytes = std::fs::read(path.abs())
                .map_err(|e| ToolError::Io(format!("{}: {e}", path.display())))?;
            if looks_binary(&bytes) {
                return Err(ToolError::Execution(format!("{} is a binary file", path.display())));
            }
            let text = String::from_utf8_lossy(&bytes);
            let lines = text.lines().count();
            let Some(lang) = Lang::of_path(path.rel()) else {
                return Ok(ToolOutput::text(format!(
                    "{}: {lines} lines; no symbol extractor for this file type (use code.read_range or code.grep)",
                    path.display()
                ))
                .untrusted());
            };
            let symbols = extract(lang, &text);
            let mut out = format!(
                "{} ({}, {lines} lines, {} symbols)\n",
                path.display(),
                lang.name(),
                symbols.len()
            );
            for s in &symbols {
                let depth = s.container.as_deref().map_or(0, |c| c.split("::").count());
                out.push_str(&format!(
                    "{:>6} {}{} {} | {}\n",
                    s.line,
                    "  ".repeat(depth),
                    s.kind.as_str(),
                    s.name,
                    s.signature
                ));
            }
            let cut = cap(&mut out, MAX_OUTPUT_BYTES, "use code.symbols with a path to page through it");
            Ok(ToolOutput::text(out)
                .with_data(json!({"path": path.rel(), "language": lang.name(), "symbols": symbols.len(), "lines": lines}))
                .untrusted()
                .truncated(cut))
        })
        .await
    }
}

pub struct CodeGrep {
    descriptor: ToolDescriptor,
    shared: CodeTools,
}

impl CodeGrep {
    pub fn new(shared: CodeTools) -> Self {
        let descriptor = describe(
            "code.grep",
            "Search code",
            "Search the project's indexed text files (respects .gitignore; skips target, \
             node_modules, binaries, oversized and sensitive files) for a regular expression, with \
             context lines. Bounded: page with offset.",
            json!({
                "type": "object",
                "required": ["pattern"],
                "additionalProperties": false,
                "properties": {
                    "pattern": {"type": "string", "minLength": 1, "maxLength": 1000, "description": "Regular expression (Rust regex syntax), or literal text with literal=true."},
                    "literal": {"type": "boolean", "description": "Treat pattern as plain text. Default false."},
                    "case_sensitive": {"type": "boolean", "description": "Default false."},
                    "path": {"type": "string", "minLength": 1, "maxLength": 1000, "description": "Only under this directory or in this file."},
                    "glob": {"type": "string", "minLength": 1, "maxLength": 200, "description": "Only files whose path or name matches, e.g. *.lua or crates/**/*.rs."},
                    "context": {"type": "integer", "minimum": 0, "maximum": 10, "description": "Context lines before and after each match (default 2)."},
                    "max_matches": {"type": "integer", "minimum": 1, "maximum": 500, "description": "Matches per page (default 50)."},
                    "offset": {"type": "integer", "minimum": 0, "description": "Matches to skip (paging)."}
                }
            }),
            "Blocks of path:line: match and path-line- context lines, separated by --.",
            Duration::from_secs(120),
        );
        Self { descriptor, shared }
    }
}

#[async_trait]
impl Tool for CodeGrep {
    fn descriptor(&self) -> &ToolDescriptor {
        &self.descriptor
    }

    async fn execute(&self, ctx: &ToolContext, args: Value) -> Result<ToolOutput, ToolError> {
        let root = self.shared.worktree(ctx)?;
        let pattern = str_arg(&args, "pattern")?;
        let pattern = if opt_bool(&args, "literal", false) {
            regex::escape(pattern)
        } else {
            pattern.to_string()
        };
        let regex = RegexBuilder::new(&pattern)
            .case_insensitive(!opt_bool(&args, "case_sensitive", false))
            .size_limit(1024 * 1024)
            .build()
            .map_err(|e| ToolError::InvalidArguments(format!("invalid regular expression: {e}")))?;
        let path_prefix = match opt_str(&args, "path") {
            Some(p) => Some(resolve(ctx, p)?.rel().to_string()),
            None => None,
        };
        let query = GrepQuery {
            regex,
            path_prefix,
            glob: opt_str(&args, "glob").map(str::to_string),
            context: opt_usize(&args, "context", 2, 10),
            offset: opt_usize(&args, "offset", 0, usize::MAX),
            max_matches: opt_usize(&args, "max_matches", 50, 500).max(1),
            max_bytes: MAX_OUTPUT_BYTES - 1024,
        };
        let shared = self.shared.clone();
        blocking(move || {
            shared.with_index(&root, |index, stats| {
                let r = grep(&root, index, &query);
                let mut text = if r.shown == 0 {
                    format!("no matches ({} files searched)", r.files_searched)
                } else {
                    r.text.clone()
                };
                if r.truncated {
                    text.push_str(&format!(
                        "[... more matches; next page: offset {} ...]\n",
                        query.offset + r.shown
                    ));
                }
                if !r.unreadable.is_empty() {
                    text.push_str(&format!(
                        "[{} indexed files could not be read now]\n",
                        r.unreadable.len()
                    ));
                }
                ToolOutput::text(text)
                    .with_data(json!({
                        "shown": r.shown,
                        "offset": query.offset,
                        "files_searched": r.files_searched,
                        "unreadable": r.unreadable,
                        "more": r.truncated,
                        "refresh": stats,
                    }))
                    .untrusted()
                    .truncated(r.truncated)
            })
        })
        .await
    }
}

pub struct CodeReadRange {
    descriptor: ToolDescriptor,
    shared: CodeTools,
}

impl CodeReadRange {
    pub fn new(shared: CodeTools) -> Self {
        let descriptor = describe(
            "code.read_range",
            "Read lines",
            "Read lines start..end (1-based, inclusive) of a text file, at most 400 lines per call. \
             Use the line numbers from code.outline, code.symbols or code.grep instead of reading \
             whole files.",
            json!({
                "type": "object",
                "required": ["path", "start"],
                "additionalProperties": false,
                "properties": {
                    "path": {"type": "string", "minLength": 1, "maxLength": 1000, "description": "Workspace-relative file path."},
                    "start": {"type": "integer", "minimum": 1, "description": "First line (1-based)."},
                    "end": {"type": "integer", "minimum": 1, "description": "Last line, inclusive (default start+99; capped at start+399)."}
                }
            }),
            "The lines, each prefixed with its number.",
            Duration::from_secs(30),
        );
        Self { descriptor, shared }
    }
}

#[async_trait]
impl Tool for CodeReadRange {
    fn descriptor(&self) -> &ToolDescriptor {
        &self.descriptor
    }

    async fn execute(&self, ctx: &ToolContext, args: Value) -> Result<ToolOutput, ToolError> {
        self.shared.worktree(ctx)?;
        let path = resolve(ctx, str_arg(&args, "path")?)?;
        let start = opt_usize(&args, "start", 1, usize::MAX).max(1);
        let requested_end = opt_usize(&args, "end", start + 99, usize::MAX);
        if requested_end < start {
            return Err(ToolError::InvalidArguments(
                "end must not be before start".into(),
            ));
        }
        let end = requested_end.min(start + MAX_RANGE_LINES - 1);
        blocking(move || {
            regular_file(&path)?;
            let file = std::fs::File::open(path.abs())
                .map_err(|e| ToolError::Io(format!("{}: {e}", path.display())))?;
            let mut reader = BufReader::new(file);
            let mut buf = Vec::new();
            let mut out = String::new();
            let mut n = 0usize;
            let mut more = false;
            loop {
                buf.clear();
                let read = reader
                    .read_until(b'\n', &mut buf)
                    .map_err(|e| ToolError::Io(format!("{}: {e}", path.display())))?;
                if read == 0 {
                    break;
                }
                n += 1;
                if n < start {
                    continue;
                }
                if n > end {
                    more = true;
                    break;
                }
                if buf.contains(&0) {
                    return Err(ToolError::Execution(format!(
                        "{} is a binary file",
                        path.display()
                    )));
                }
                let line = String::from_utf8_lossy(&buf);
                let line = line.trim_end_matches(['\n', '\r']);
                let shown: String = line.chars().take(MAX_LINE_CHARS * 4).collect();
                out.push_str(&format!("{n:>6}  {shown}\n"));
                if out.len() > MAX_OUTPUT_BYTES {
                    break;
                }
            }
            if n < start {
                return Err(ToolError::InvalidArguments(format!(
                    "{} has only {n} lines",
                    path.display()
                )));
            }
            let last = n.min(end);
            let cut = cap(&mut out, MAX_OUTPUT_BYTES, "request fewer lines");
            if more {
                out.push_str(&format!(
                    "[... more lines follow; continue with start={} ...]\n",
                    last + 1
                ));
            }
            // Cut short of what was asked: by the line cap or the byte cap.
            let cut = cut || (more && requested_end > end);
            Ok(ToolOutput::text(out)
                .with_data(json!({"path": path.rel(), "start": start, "end": last, "more": more}))
                .untrusted()
                .truncated(cut))
        })
        .await
    }
}
