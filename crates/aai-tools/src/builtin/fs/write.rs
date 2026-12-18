//! `fs.write` and `fs.edit`.

use super::*;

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
