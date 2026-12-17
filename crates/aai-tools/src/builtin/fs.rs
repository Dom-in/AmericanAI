//! File tools. Every path goes through [`Workspace::resolve_checked`], both
//! when the call is assessed and again when it executes.
//!
//! | id        | permission | risk   | effect |
//! |-----------|------------|--------|--------|
//! | fs.read   | fs.read    | Low    | Read   |
//! | fs.list   | fs.list    | Low    | Read   |
//! | fs.write  | fs.write   | Medium | Write  |
//! | fs.edit   | fs.edit    | Medium | Write  |
//! | fs.delete | fs.delete  | High   | Write  |
//! | fs.move   | fs.move    | Medium | Write  |
//!
//! Touching a sensitive file (see [`crate::workspace::sensitive_reason`])
//! additionally requires `fs.sensitive`.

use super::ignore::{EntryKind, IgnoreRules, walk};
use super::{blocking, describe, opt_bool, opt_str, opt_u64, str_arg};
use crate::context::ToolContext;
use crate::descriptor::{Effect, ExecEnvironment, ToolDescriptor, perm};
use crate::error::ToolError;
use crate::output::ToolOutput;
use crate::tool::{CallAssessment, Tool};
use crate::workspace::{Access, ResolvedPath};
use aai_core::RiskLevel;
use async_trait::async_trait;
use serde_json::{Value, json};
use std::ops::ControlFlow;
use std::path::Path;
use std::time::{Duration, Instant};

/// Largest file `fs.read`, `fs.edit` and `fs.search` will load.
pub(crate) const MAX_FILE_BYTES: u64 = 16 * 1024 * 1024;
const READ_DEFAULT_BYTES: u64 = 64 * 1024;
const READ_MAX_BYTES: u64 = 256 * 1024;
const LIST_DEFAULT_ENTRIES: u64 = 500;
const LIST_MAX_ENTRIES: u64 = 5000;

/// Resolve each path now so that escapes and missing sensitive-file
/// permission refuse the call before any approval is requested or work starts.
fn assess_paths(
    tool: &dyn Tool,
    ctx: &ToolContext,
    verb: &str,
    paths: &[(&str, Access)],
) -> Result<CallAssessment, ToolError> {
    let mut shown = Vec::new();
    for (path, access) in paths {
        let resolved = ctx
            .workspace
            .resolve_checked(path, *access, &ctx.permissions)?;
        shown.push(resolved.display().to_string());
    }
    Ok(CallAssessment {
        risk: tool.descriptor().risk,
        extra_permissions: Vec::new(),
        summary: format!("{verb} {}", shown.join(" -> ")),
    })
}

fn resolve(ctx: &ToolContext, path: &str, access: Access) -> Result<ResolvedPath, ToolError> {
    ctx.workspace
        .resolve_checked(path, access, &ctx.permissions)
}

/// True if the first block of the file contains a NUL byte.
pub(crate) fn looks_binary(bytes: &[u8]) -> bool {
    bytes.iter().take(8192).any(|b| *b == 0)
}

/// Load a regular file, refusing directories and oversized files.
pub(crate) fn read_capped(path: &ResolvedPath) -> Result<Vec<u8>, ToolError> {
    let meta = std::fs::metadata(path.abs())
        .map_err(|e| ToolError::io(format!("reading {}", path.display()), e))?;
    if meta.is_dir() {
        return Err(ToolError::Execution(format!(
            "{} is a directory; use fs.list",
            path.display()
        )));
    }
    if meta.len() > MAX_FILE_BYTES {
        return Err(ToolError::Execution(format!(
            "{} is {} bytes; files over {MAX_FILE_BYTES} bytes are not loaded",
            path.display(),
            meta.len()
        )));
    }
    std::fs::read(path.abs()).map_err(|e| ToolError::io(format!("reading {}", path.display()), e))
}

/// Write through a temporary sibling and rename, so a crash or kill mid-write
/// never leaves a half-written file in place of the original.
fn write_atomic(target: &Path, bytes: &[u8]) -> Result<(), ToolError> {
    let dir = target
        .parent()
        .ok_or_else(|| ToolError::Execution("target has no parent directory".into()))?;
    let name = target
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let tmp = dir.join(format!(".{name}.{}.aai-tmp", uuid::Uuid::now_v7().simple()));
    std::fs::write(&tmp, bytes).map_err(|e| ToolError::io("writing temporary file", e))?;
    if let Err(e) = std::fs::rename(&tmp, target) {
        if let Err(cleanup) = std::fs::remove_file(&tmp) {
            tracing::warn!(path = %tmp.display(), error = %cleanup, "could not remove temporary file after failed write");
        }
        return Err(ToolError::io("replacing target file", e));
    }
    Ok(())
}

// ---------------------------------------------------------------- fs.read

pub struct ReadFile {
    descriptor: ToolDescriptor,
}

impl ReadFile {
    pub fn new() -> Self {
        let mut descriptor = describe(
            "fs.read",
            "Read file",
            "Read a text file from the project workspace. Use start_line/end_line (1-based, inclusive) to read part of a large file.",
            json!({
                "type": "object",
                "required": ["path"],
                "additionalProperties": false,
                "properties": {
                    "path": {"type": "string", "minLength": 1, "description": "Workspace-relative file path."},
                    "start_line": {"type": "integer", "minimum": 1, "description": "First line to return (1-based)."},
                    "end_line": {"type": "integer", "minimum": 1, "description": "Last line to return (inclusive)."},
                    "max_bytes": {"type": "integer", "minimum": 1, "maximum": READ_MAX_BYTES, "description": "Cap on returned bytes (default 65536)."}
                }
            }),
            "The file text. When cut short, data.next_line says where to continue.",
            perm::FS_READ,
            ExecEnvironment::Workspace,
            Duration::from_secs(30),
            RiskLevel::Low,
            Effect::Read,
        );
        descriptor.limits.max_output_bytes = READ_MAX_BYTES as usize + 1024;
        Self { descriptor }
    }
}

impl Default for ReadFile {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl Tool for ReadFile {
    fn descriptor(&self) -> &ToolDescriptor {
        &self.descriptor
    }

    fn assess(&self, ctx: &ToolContext, args: &Value) -> Result<CallAssessment, ToolError> {
        assess_paths(self, ctx, "read", &[(str_arg(args, "path")?, Access::Read)])
    }

    async fn execute(&self, ctx: &ToolContext, args: Value) -> Result<ToolOutput, ToolError> {
        let path = resolve(ctx, str_arg(&args, "path")?, Access::Read)?;
        let start = opt_u64(&args, "start_line").unwrap_or(1).max(1);
        let end = opt_u64(&args, "end_line");
        let max_bytes = opt_u64(&args, "max_bytes")
            .unwrap_or(READ_DEFAULT_BYTES)
            .min(READ_MAX_BYTES) as usize;
        if end.is_some_and(|e| e < start) {
            return Err(ToolError::InvalidArguments(
                "end_line must not be before start_line".into(),
            ));
        }

        blocking(move || {
            let bytes = read_capped(&path)?;
            if looks_binary(&bytes) {
                return Err(ToolError::Execution(format!("{} looks like a binary file ({} bytes); it was not read", path.display(), bytes.len())));
            }
            let text = String::from_utf8_lossy(&bytes);
            let total_lines = text.split_inclusive('\n').count() as u64;
            if start > total_lines.max(1) {
                return Err(ToolError::Execution(format!("start_line {start} is past the end of {} ({total_lines} lines)", path.display())));
            }
            let last_wanted = end.unwrap_or(u64::MAX).min(total_lines);

            let mut content = String::new();
            let mut last_returned = start.saturating_sub(1);
            let mut truncated = false;
            for (index, line) in text.split_inclusive('\n').enumerate() {
                let number = index as u64 + 1;
                if number < start {
                    continue;
                }
                if number > last_wanted {
                    break;
                }
                if content.len() + line.len() > max_bytes {
                    truncated = true;
                    if content.is_empty() {
                        // A single line longer than the cap: return its beginning.
                        let mut cut = max_bytes.min(line.len());
                        while cut > 0 && !line.is_char_boundary(cut) {
                            cut -= 1;
                        }
                        content.push_str(&line[..cut]);
                        last_returned = number;
                    }
                    break;
                }
                content.push_str(line);
                last_returned = number;
            }
            let next_line = (truncated && last_returned < total_lines).then_some(last_returned + 1);
            if truncated {
                content.push_str(&format!(
                    "\n[... truncated at {max_bytes} bytes: returned lines {start}-{last_returned} of {total_lines}; continue with start_line={} ...]",
                    last_returned + 1
                ));
            }
            Ok(ToolOutput::text(content)
                .with_data(json!({
                    "path": path.rel(),
                    "size_bytes": bytes.len(),
                    "total_lines": total_lines,
                    "start_line": start,
                    "end_line": last_returned,
                    "truncated": truncated,
                    "next_line": next_line,
                }))
                .untrusted()
                .truncated(truncated))
        })
        .await
    }
}

// ---------------------------------------------------------------- fs.list

pub struct ListDir {
    descriptor: ToolDescriptor,
}

impl ListDir {
    pub fn new() -> Self {
        let descriptor = describe(
            "fs.list",
            "List directory",
            "List files and directories in the project workspace. Recursive listings skip .git, target, node_modules and .gitignore'd paths.",
            json!({
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "path": {"type": "string", "minLength": 1, "description": "Workspace-relative directory (default: workspace root)."},
                    "recursive": {"type": "boolean", "description": "Descend into subdirectories (default false)."},
                    "max_entries": {"type": "integer", "minimum": 1, "maximum": LIST_MAX_ENTRIES, "description": "Cap on entries returned (default 500)."}
                }
            }),
            "One entry per line: kind, path, and size for files.",
            perm::FS_LIST,
            ExecEnvironment::Workspace,
            Duration::from_secs(30),
            RiskLevel::Low,
            Effect::Read,
        );
        Self { descriptor }
    }
}

impl Default for ListDir {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl Tool for ListDir {
    fn descriptor(&self) -> &ToolDescriptor {
        &self.descriptor
    }

    fn assess(&self, ctx: &ToolContext, args: &Value) -> Result<CallAssessment, ToolError> {
        assess_paths(
            self,
            ctx,
            "list",
            &[(opt_str(args, "path").unwrap_or("."), Access::Read)],
        )
    }

    async fn execute(&self, ctx: &ToolContext, args: Value) -> Result<ToolOutput, ToolError> {
        let start = resolve(ctx, opt_str(&args, "path").unwrap_or("."), Access::Read)?;
        let recursive = opt_bool(&args, "recursive", false);
        let max_entries = opt_u64(&args, "max_entries")
            .unwrap_or(LIST_DEFAULT_ENTRIES)
            .min(LIST_MAX_ENTRIES) as usize;
        let workspace = ctx.workspace.clone();
        let deadline = Instant::now()
            + self
                .descriptor
                .timeout
                .saturating_sub(Duration::from_secs(2));

        blocking(move || {
            if !start.abs().is_dir() {
                return Err(ToolError::Execution(format!("{} is not a directory", start.display())));
            }
            // Ignore rules only prune recursive walks; an explicit listing shows what is there.
            let rules = if recursive { IgnoreRules::load(workspace.root())? } else { IgnoreRules::default() };
            let mut lines = Vec::new();
            let mut entries = Vec::new();
            let mut truncated = false;
            let unreadable = walk(&workspace, &start, &rules, recursive, &mut |entry| {
                if entries.len() >= max_entries || Instant::now() > deadline {
                    truncated = true;
                    return ControlFlow::Break(());
                }
                let (kind, line) = match entry.kind {
                    EntryKind::Dir => ("dir", format!("dir   {}/", entry.rel)),
                    EntryKind::File => ("file", format!("file  {} ({} bytes)", entry.rel, entry.size)),
                    EntryKind::Link => ("link", format!("link  {} (not followed)", entry.rel)),
                };
                lines.push(line);
                entries.push(json!({"path": entry.rel, "type": kind, "size": entry.size}));
                ControlFlow::Continue(())
            })?;
            let mut content = if lines.is_empty() { format!("{} is empty", start.display()) } else { lines.join("\n") };
            if truncated {
                content.push_str(&format!("\n[... listing truncated at {} entries ...]", entries.len()));
            }
            Ok(ToolOutput::text(content)
                .with_data(json!({"path": start.rel(), "entries": entries, "truncated": truncated, "unreadable": unreadable}))
                .untrusted()
                .truncated(truncated))
        })
        .await
    }
}

// ---------------------------------------------------------------- fs.write

pub struct WriteFile {
    descriptor: ToolDescriptor,
}

impl WriteFile {
    pub fn new() -> Self {
        let descriptor = describe(
            "fs.write",
            "Write file",
            "Create a file in the project workspace or replace its whole content. Parent directories are created as needed.",
            json!({
                "type": "object",
                "required": ["path", "content"],
                "additionalProperties": false,
                "properties": {
                    "path": {"type": "string", "minLength": 1, "description": "Workspace-relative file path."},
                    "content": {"type": "string", "description": "Full new content of the file."},
                    "overwrite": {"type": "boolean", "description": "Replace an existing file (default true). Set false to fail if it exists."}
                }
            }),
            "Confirmation with the byte count; files_modified lists the path.",
            perm::FS_WRITE,
            ExecEnvironment::Workspace,
            Duration::from_secs(30),
            RiskLevel::Medium,
            Effect::Write,
        );
        Self { descriptor }
    }
}

impl Default for WriteFile {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl Tool for WriteFile {
    fn descriptor(&self) -> &ToolDescriptor {
        &self.descriptor
    }

    fn assess(&self, ctx: &ToolContext, args: &Value) -> Result<CallAssessment, ToolError> {
        let mut a = assess_paths(
            self,
            ctx,
            "write",
            &[(str_arg(args, "path")?, Access::Write)],
        )?;
        a.summary
            .push_str(&format!(" ({} bytes)", str_arg(args, "content")?.len()));
        Ok(a)
    }

    async fn execute(&self, ctx: &ToolContext, args: Value) -> Result<ToolOutput, ToolError> {
        let path = resolve(ctx, str_arg(&args, "path")?, Access::Write)?;
        let content = str_arg(&args, "content")?.to_string();
        let overwrite = opt_bool(&args, "overwrite", true);

        blocking(move || {
            if path.is_root() {
                return Err(ToolError::Execution(
                    "the workspace root is a directory, not a file".into(),
                ));
            }
            let existed = match std::fs::metadata(path.abs()) {
                Ok(meta) if meta.is_dir() => {
                    return Err(ToolError::Execution(format!(
                        "{} is a directory",
                        path.display()
                    )));
                }
                Ok(_) if !overwrite => {
                    return Err(ToolError::Execution(format!(
                        "{} already exists and overwrite is false",
                        path.display()
                    )));
                }
                Ok(_) => true,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
                Err(e) => return Err(ToolError::io(format!("inspecting {}", path.display()), e)),
            };
            if let Some(parent) = path.abs().parent() {
                std::fs::create_dir_all(parent)
                    .map_err(|e| ToolError::io("creating parent directories", e))?;
            }
            write_atomic(path.abs(), content.as_bytes())?;
            let verb = if existed { "overwrote" } else { "created" };
            Ok(ToolOutput::text(format!(
                "{verb} {} ({} bytes)",
                path.display(),
                content.len()
            ))
            .with_data(json!({"path": path.rel(), "bytes": content.len(), "created": !existed}))
            .with_files_modified(vec![path.rel().to_string()]))
        })
        .await
    }
}

// ---------------------------------------------------------------- fs.edit

pub struct EditFile {
    descriptor: ToolDescriptor,
}

impl EditFile {
    pub fn new() -> Self {
        let descriptor = describe(
            "fs.edit",
            "Edit file",
            "Replace an exact string in a workspace file. Fails if old_string is not found, or is found more than once \
             without replace_all; include enough surrounding text to make the match unique.",
            json!({
                "type": "object",
                "required": ["path", "old_string", "new_string"],
                "additionalProperties": false,
                "properties": {
                    "path": {"type": "string", "minLength": 1, "description": "Workspace-relative file path."},
                    "old_string": {"type": "string", "minLength": 1, "description": "Exact text to replace (whitespace and line endings included)."},
                    "new_string": {"type": "string", "description": "Replacement text."},
                    "replace_all": {"type": "boolean", "description": "Replace every occurrence (default false)."}
                }
            }),
            "Confirmation with the number of replacements; files_modified lists the path.",
            perm::FS_EDIT,
            ExecEnvironment::Workspace,
            Duration::from_secs(30),
            RiskLevel::Medium,
            Effect::Write,
        );
        Self { descriptor }
    }
}

impl Default for EditFile {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl Tool for EditFile {
    fn descriptor(&self) -> &ToolDescriptor {
        &self.descriptor
    }

    fn assess(&self, ctx: &ToolContext, args: &Value) -> Result<CallAssessment, ToolError> {
        assess_paths(
            self,
            ctx,
            "edit",
            &[(str_arg(args, "path")?, Access::Write)],
        )
    }

    async fn execute(&self, ctx: &ToolContext, args: Value) -> Result<ToolOutput, ToolError> {
        let path = resolve(ctx, str_arg(&args, "path")?, Access::Write)?;
        let old = str_arg(&args, "old_string")?.to_string();
        let new = str_arg(&args, "new_string")?.to_string();
        let replace_all = opt_bool(&args, "replace_all", false);
        if old.is_empty() {
            return Err(ToolError::InvalidArguments(
                "old_string must not be empty".into(),
            ));
        }
        if old == new {
            return Err(ToolError::InvalidArguments(
                "old_string and new_string are identical; nothing to change".into(),
            ));
        }

        blocking(move || {
            let bytes = read_capped(&path)?;
            // Strict decoding: a lossy round trip would silently corrupt non-UTF-8 files.
            let text = String::from_utf8(bytes).map_err(|_| ToolError::Execution(format!("{} is not valid UTF-8; it was not edited", path.display())))?;
            let count = text.matches(&old).count();
            if count == 0 {
                return Err(ToolError::Execution(format!(
                    "old_string was not found in {}; the file was not changed. Read the file and copy the text exactly.",
                    path.display()
                )));
            }
            if count > 1 && !replace_all {
                return Err(ToolError::Execution(format!(
                    "old_string matches {count} places in {}; the file was not changed. Add surrounding context to make it unique, or set replace_all.",
                    path.display()
                )));
            }
            let updated = if replace_all { text.replace(&old, &new) } else { text.replacen(&old, &new, 1) };
            write_atomic(path.abs(), updated.as_bytes())?;
            Ok(ToolOutput::text(format!("replaced {count} occurrence(s) in {}", path.display()))
                .with_data(json!({"path": path.rel(), "replacements": count}))
                .with_files_modified(vec![path.rel().to_string()]))
        })
        .await
    }
}

// ---------------------------------------------------------------- fs.delete

pub struct DeleteFile {
    descriptor: ToolDescriptor,
}

impl DeleteFile {
    pub fn new() -> Self {
        let descriptor = describe(
            "fs.delete",
            "Delete file or directory",
            "Permanently delete a file or directory in the project workspace. Deleting a non-empty directory requires recursive=true.",
            json!({
                "type": "object",
                "required": ["path"],
                "additionalProperties": false,
                "properties": {
                    "path": {"type": "string", "minLength": 1, "description": "Workspace-relative path to delete."},
                    "recursive": {"type": "boolean", "description": "Delete a directory with all its contents (default false)."}
                }
            }),
            "Confirmation; files_modified lists the deleted path.",
            perm::FS_DELETE,
            ExecEnvironment::Workspace,
            Duration::from_secs(60),
            RiskLevel::High,
            Effect::Write,
        );
        Self { descriptor }
    }
}

impl Default for DeleteFile {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl Tool for DeleteFile {
    fn descriptor(&self) -> &ToolDescriptor {
        &self.descriptor
    }

    fn assess(&self, ctx: &ToolContext, args: &Value) -> Result<CallAssessment, ToolError> {
        let mut a = assess_paths(
            self,
            ctx,
            "delete",
            &[(str_arg(args, "path")?, Access::Write)],
        )?;
        if opt_bool(args, "recursive", false) {
            a.summary.push_str(" (recursively)");
        }
        Ok(a)
    }

    async fn execute(&self, ctx: &ToolContext, args: Value) -> Result<ToolOutput, ToolError> {
        let path = resolve(ctx, str_arg(&args, "path")?, Access::Write)?;
        let recursive = opt_bool(&args, "recursive", false);

        blocking(move || {
            if path.is_root() {
                return Err(ToolError::PolicyDenied(
                    "the workspace root itself cannot be deleted".into(),
                ));
            }
            let meta = std::fs::symlink_metadata(path.abs())
                .map_err(|e| ToolError::io(format!("inspecting {}", path.display()), e))?;
            let kind = if meta.is_dir() {
                if recursive {
                    std::fs::remove_dir_all(path.abs())
                        .map_err(|e| ToolError::io(format!("deleting {}", path.display()), e))?;
                } else {
                    std::fs::remove_dir(path.abs()).map_err(|e| {
                        ToolError::Execution(format!(
                            "could not delete directory {} (not empty? set recursive=true): {e}",
                            path.display()
                        ))
                    })?;
                }
                "directory"
            } else {
                std::fs::remove_file(path.abs())
                    .map_err(|e| ToolError::io(format!("deleting {}", path.display()), e))?;
                "file"
            };
            Ok(
                ToolOutput::text(format!("deleted {kind} {}", path.display()))
                    .with_data(json!({"path": path.rel(), "kind": kind}))
                    .with_files_modified(vec![path.rel().to_string()]),
            )
        })
        .await
    }
}

// ---------------------------------------------------------------- fs.move

pub struct MoveFile {
    descriptor: ToolDescriptor,
}

impl MoveFile {
    pub fn new() -> Self {
        let descriptor = describe(
            "fs.move",
            "Move or rename",
            "Move or rename a file or directory within the project workspace.",
            json!({
                "type": "object",
                "required": ["from", "to"],
                "additionalProperties": false,
                "properties": {
                    "from": {"type": "string", "minLength": 1, "description": "Existing workspace-relative path."},
                    "to": {"type": "string", "minLength": 1, "description": "New workspace-relative path."},
                    "overwrite": {"type": "boolean", "description": "Replace an existing file at the destination (default false)."}
                }
            }),
            "Confirmation; files_modified lists both paths.",
            perm::FS_MOVE,
            ExecEnvironment::Workspace,
            Duration::from_secs(30),
            RiskLevel::Medium,
            Effect::Write,
        );
        Self { descriptor }
    }
}

impl Default for MoveFile {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl Tool for MoveFile {
    fn descriptor(&self) -> &ToolDescriptor {
        &self.descriptor
    }

    fn assess(&self, ctx: &ToolContext, args: &Value) -> Result<CallAssessment, ToolError> {
        assess_paths(
            self,
            ctx,
            "move",
            &[
                (str_arg(args, "from")?, Access::Write),
                (str_arg(args, "to")?, Access::Write),
            ],
        )
    }

    async fn execute(&self, ctx: &ToolContext, args: Value) -> Result<ToolOutput, ToolError> {
        let from = resolve(ctx, str_arg(&args, "from")?, Access::Write)?;
        let to = resolve(ctx, str_arg(&args, "to")?, Access::Write)?;
        let overwrite = opt_bool(&args, "overwrite", false);

        blocking(move || {
            if from.is_root() || to.is_root() {
                return Err(ToolError::PolicyDenied(
                    "the workspace root cannot be moved or replaced".into(),
                ));
            }
            if from.abs() == to.abs() {
                return Err(ToolError::InvalidArguments(
                    "from and to are the same path".into(),
                ));
            }
            if to.abs().starts_with(from.abs()) {
                return Err(ToolError::InvalidArguments(
                    "cannot move a directory into itself".into(),
                ));
            }
            std::fs::symlink_metadata(from.abs())
                .map_err(|e| ToolError::io(format!("inspecting {}", from.display()), e))?;
            match std::fs::symlink_metadata(to.abs()) {
                Ok(meta) if meta.is_dir() => {
                    return Err(ToolError::Execution(format!(
                        "destination {} is an existing directory",
                        to.display()
                    )));
                }
                Ok(_) if !overwrite => {
                    return Err(ToolError::Execution(format!(
                        "destination {} already exists and overwrite is false",
                        to.display()
                    )));
                }
                Ok(_) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(ToolError::io(format!("inspecting {}", to.display()), e)),
            }
            if let Some(parent) = to.abs().parent() {
                std::fs::create_dir_all(parent)
                    .map_err(|e| ToolError::io("creating parent directories", e))?;
            }
            std::fs::rename(from.abs(), to.abs()).map_err(|e| {
                ToolError::io(format!("moving {} to {}", from.display(), to.display()), e)
            })?;
            Ok(
                ToolOutput::text(format!("moved {} to {}", from.display(), to.display()))
                    .with_data(json!({"from": from.rel(), "to": to.rel()}))
                    .with_files_modified(vec![from.rel().to_string(), to.rel().to_string()]),
            )
        })
        .await
    }
}
