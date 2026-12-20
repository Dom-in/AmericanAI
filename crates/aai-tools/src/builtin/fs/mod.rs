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
use crate::destructive::Destructive;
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

mod manage;
mod read;
mod write;

pub use manage::{DeleteFile, MoveFile};
pub use read::{ListDir, ReadFile};
pub use write::{EditFile, WriteFile};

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
