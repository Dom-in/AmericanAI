//! `fs.delete` and `fs.move`.

use super::*;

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

    /// A recursive delete of a folder is destructive: it always asks, and the
    /// folder's files are snapshotted first.
    fn destructive(&self, ctx: &ToolContext, args: &Value) -> Option<Destructive> {
        if !opt_bool(args, "recursive", false) {
            return None;
        }
        let raw = opt_str(args, "path")?;
        let path = resolve(ctx, raw, Access::Write).ok()?;
        // The workspace root is refused outright when the call runs; a link
        // is removed as itself. Neither is a folder delete to snapshot.
        let is_dir = std::fs::symlink_metadata(path.abs()).is_ok_and(|m| m.is_dir());
        if path.is_root() || !is_dir {
            return None;
        }
        let mut d = Destructive {
            summary: vec![format!(
                "deletes the folder `{}` and everything in it",
                path.display()
            )],
            ..Destructive::default()
        };
        d.capture(ctx.workspace.root(), path.abs(), raw);
        Some(d)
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
