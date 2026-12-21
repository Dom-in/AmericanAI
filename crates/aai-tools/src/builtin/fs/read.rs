//! `fs.read` and `fs.list`.

use super::*;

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
                let modified = entry.modified.map(|t| chrono::DateTime::<chrono::Utc>::from(t).to_rfc3339());
                entries.push(json!({"path": entry.rel, "type": kind, "size": entry.size, "modified": modified}));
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
