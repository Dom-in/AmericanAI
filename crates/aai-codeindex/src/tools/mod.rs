//! The `code.*` tools over the index. All are read-only and Low risk, mark
//! their output untrusted (the gatekeeper fences it), resolve every path
//! through the run's [`aai_tools::Workspace`] and bound their output.

mod files;
mod map;

pub use files::{CodeGrep, CodeOutline, CodeReadRange};
pub use map::{CodeMap, CodeSymbols};

use crate::index::{CodeIndex, IndexError, IndexOptions, RefreshStats};
use aai_core::RiskLevel;
use aai_tools::{
    Access, Effect, ExecEnvironment, ResolvedPath, ResourceLimits, ToolContext, ToolDescriptor,
    ToolError,
};
use serde_json::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

/// Cap on any tool's textual output.
pub const MAX_OUTPUT_BYTES: usize = 64 * 1024;

type Slot = Arc<Mutex<Option<CodeIndex>>>;

/// State shared by the tools: allowed roots, the cache directory and one
/// in-memory index per worktree (refreshed incrementally on every call).
#[derive(Clone)]
pub struct CodeTools {
    roots: Arc<Vec<PathBuf>>,
    cache_dir: PathBuf,
    options: IndexOptions,
    indexes: Arc<Mutex<HashMap<PathBuf, Slot>>>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|poisoned| {
        tracing::warn!(
            "code index lock was poisoned by a panicking call; continuing with its state"
        );
        poisoned.into_inner()
    })
}

pub(crate) fn index_error(e: IndexError) -> ToolError {
    ToolError::Io(format!("code index: {e}"))
}

impl CodeTools {
    /// `roots` are canonicalised here and must exist. An empty list means
    /// the run's workspace is the only boundary.
    pub fn new(
        roots: &[PathBuf],
        cache_dir: PathBuf,
        options: IndexOptions,
    ) -> Result<Self, ToolError> {
        if options.max_file_bytes == 0 || options.max_files == 0 {
            return Err(ToolError::Registration(
                "IndexOptions limits must be greater than zero".into(),
            ));
        }
        let mut canonical = Vec::with_capacity(roots.len());
        for root in roots {
            let c = std::fs::canonicalize(root).map_err(|e| {
                ToolError::Registration(format!(
                    "code index root {} cannot be opened: {e}",
                    root.display()
                ))
            })?;
            if !c.is_dir() {
                return Err(ToolError::Registration(format!(
                    "code index root {} is not a directory",
                    root.display()
                )));
            }
            canonical.push(c);
        }
        Ok(Self {
            roots: Arc::new(canonical),
            cache_dir,
            options,
            indexes: Arc::new(Mutex::new(HashMap::new())),
        })
    }

    /// The run's worktree, if it lies inside an allowed root.
    pub(crate) fn worktree(&self, ctx: &ToolContext) -> Result<PathBuf, ToolError> {
        let root = ctx.workspace.root().to_path_buf();
        if self.roots.is_empty() {
            return Ok(root);
        }
        let canonical = std::fs::canonicalize(&root)
            .map_err(|e| ToolError::Io(format!("workspace root {}: {e}", root.display())))?;
        if self.roots.iter().any(|r| canonical.starts_with(r)) {
            Ok(root)
        } else {
            Err(ToolError::PolicyDenied(
                "this run's workspace is outside the roots the code tools may index".into(),
            ))
        }
    }

    /// Refresh the worktree's index and run `f` on it (blocking; call from
    /// the blocking pool).
    pub(crate) fn with_index<T>(
        &self,
        root: &Path,
        f: impl FnOnce(&CodeIndex, &RefreshStats) -> T,
    ) -> Result<T, ToolError> {
        let slot = lock(&self.indexes)
            .entry(root.to_path_buf())
            .or_default()
            .clone();
        let mut guard = lock(&slot);
        let stats = match guard.as_mut() {
            Some(index) => {
                let stats = index.refresh(root, self.options);
                if stats.changed() {
                    index
                        .save(&CodeIndex::cache_path(&self.cache_dir, root))
                        .map_err(index_error)?;
                }
                stats
            }
            None => {
                let (index, stats) =
                    CodeIndex::open(root, &self.cache_dir, self.options).map_err(index_error)?;
                *guard = Some(index);
                stats
            }
        };
        let index = guard
            .as_ref()
            .ok_or_else(|| ToolError::Execution("code index missing after refresh".into()))?;
        Ok(f(index, &stats))
    }
}

/// Descriptor shorthand: Low risk, read-only, workspace-confined.
pub(crate) fn describe(
    id: &str,
    name: &str,
    description: &str,
    input_schema: Value,
    output_description: &str,
    timeout: Duration,
) -> ToolDescriptor {
    ToolDescriptor {
        id: id.to_string(),
        name: name.to_string(),
        description: description.to_string(),
        input_schema,
        output_description: output_description.to_string(),
        permission: crate::perm::CODE_READ.to_string(),
        environment: ExecEnvironment::Workspace,
        timeout,
        limits: ResourceLimits {
            max_output_bytes: MAX_OUTPUT_BYTES + 1024,
            max_input_bytes: 16 * 1024,
        },
        risk: RiskLevel::Low,
        effect: Effect::Read,
        version: "1.0.0".to_string(),
    }
}

pub(crate) fn opt_str<'a>(args: &'a Value, key: &str) -> Option<&'a str> {
    args.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

pub(crate) fn str_arg<'a>(args: &'a Value, key: &str) -> Result<&'a str, ToolError> {
    opt_str(args, key)
        .ok_or_else(|| ToolError::InvalidArguments(format!("missing string argument {key:?}")))
}

pub(crate) fn opt_bool(args: &Value, key: &str, default: bool) -> bool {
    args.get(key).and_then(Value::as_bool).unwrap_or(default)
}

/// An optional non-negative integer, clamped to `max`.
pub(crate) fn opt_usize(args: &Value, key: &str, default: usize, max: usize) -> usize {
    args.get(key)
        .and_then(Value::as_u64)
        .map_or(default, |v| usize::try_from(v).unwrap_or(max))
        .min(max)
}

/// Resolve a model-supplied path for reading (confinement and the
/// sensitive-file rule come from the workspace).
pub(crate) fn resolve(ctx: &ToolContext, path: &str) -> Result<ResolvedPath, ToolError> {
    ctx.workspace
        .resolve_checked(path, Access::Read, &ctx.permissions)
}

/// Run blocking work off the async executor, keeping panics contained.
pub(crate) async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> Result<T, ToolError> + Send + 'static,
) -> Result<T, ToolError> {
    match tokio::task::spawn_blocking(f).await {
        Ok(result) => result,
        Err(e) if e.is_panic() => Err(ToolError::Panicked("code tool task panicked".into())),
        Err(e) => Err(ToolError::Execution(format!("code tool task failed: {e}"))),
    }
}

/// Cut `text` to `max` bytes on a char boundary with a marker. Returns whether it was cut.
pub(crate) fn cap(text: &mut String, max: usize, hint: &str) -> bool {
    if text.len() <= max {
        return false;
    }
    let mut at = max;
    while at > 0 && !text.is_char_boundary(at) {
        at -= 1;
    }
    text.truncate(at);
    text.push_str(&format!("\n[... output cut at {at} bytes; {hint} ...]"));
    true
}
