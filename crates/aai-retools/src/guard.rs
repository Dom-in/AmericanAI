//! Where the tools may read, and how much.
//!
//! A model-supplied path is resolved by the run's [`Workspace`] first
//! (`resolve_checked`: rejects `..`, absolute paths outside, drive changes,
//! alternate data streams, device names, links that leave the root, and
//! sensitive files without `fs.sensitive`). The canonical target is then
//! checked again here: it must be inside the run's workspace and, when roots
//! were configured, inside one of them. Only regular files are read.

use crate::{ReLimits, TargetAuthoriser};
use aai_tools::{Access, ToolContext, ToolError};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::PathBuf;
use std::sync::Arc;

/// A regular file proven to be inside the allowed roots.
#[derive(Debug, Clone)]
pub(crate) struct Target {
    /// Canonical path (as the OS reports it).
    pub abs: PathBuf,
    /// Workspace-relative display form, for output.
    pub display: String,
    pub len: u64,
}

#[derive(Clone)]
pub(crate) struct Guard {
    roots: Arc<Vec<PathBuf>>,
    pub limits: ReLimits,
    /// The owner's recorded authorisation, checked for every target before
    /// it is opened (see [`TargetAuthoriser`]).
    authoriser: Option<Arc<dyn TargetAuthoriser>>,
}

impl std::fmt::Debug for Guard {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Guard")
            .field("roots", &self.roots)
            .field("limits", &self.limits)
            .field("authorised", &self.authoriser.is_some())
            .finish()
    }
}

fn rejected(path: &str, reason: impl Into<String>) -> ToolError {
    ToolError::PathRejected {
        path: path.to_string(),
        reason: reason.into(),
    }
}

impl Guard {
    pub fn new(roots: &[PathBuf], limits: ReLimits) -> Result<Self, ToolError> {
        let mut canonical = Vec::with_capacity(roots.len());
        for root in roots {
            let c = std::fs::canonicalize(root).map_err(|e| {
                ToolError::Registration(format!(
                    "reverse-engineering root {} cannot be opened: {e}",
                    root.display()
                ))
            })?;
            if !c.is_dir() {
                return Err(ToolError::Registration(format!(
                    "reverse-engineering root {} is not a directory",
                    root.display()
                )));
            }
            canonical.push(c);
        }
        Ok(Self {
            roots: Arc::new(canonical),
            limits,
            authoriser: None,
        })
    }

    /// Require the owner's authorisation for every target.
    pub fn with_authoriser(mut self, authoriser: Arc<dyn TargetAuthoriser>) -> Self {
        self.authoriser = Some(authoriser);
        self
    }

    /// Resolve two inputs, rejecting a path that leaves the workspace before
    /// either is looked up, so a bad path is reported as such (and is never
    /// masked by the other argument's "not found").
    pub async fn target_pair(
        &self,
        ctx: &ToolContext,
        first: &str,
        second: &str,
    ) -> Result<(Target, Target), ToolError> {
        for input in [first, second] {
            ctx.workspace
                .resolve_checked(input, Access::Read, &ctx.permissions)?;
        }
        Ok((
            self.target(ctx, first).await?,
            self.target(ctx, second).await?,
        ))
    }

    /// Resolve `input` to a readable regular file inside the allowed roots.
    /// With an authoriser, the workspace-relative path must be covered by
    /// the owner's authorisation for the run's task; this is checked before
    /// the file is looked up, so a refusal reveals nothing about it.
    pub async fn target(&self, ctx: &ToolContext, input: &str) -> Result<Target, ToolError> {
        let resolved = ctx
            .workspace
            .resolve_checked(input, Access::Read, &ctx.permissions)?;
        if let Some(auth) = &self.authoriser {
            auth.authorise(ctx.company_id, ctx.task_id, resolved.rel())
                .await
                .map_err(ToolError::PolicyDenied)?;
        }
        let abs = std::fs::canonicalize(resolved.abs()).map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => ToolError::NotFound {
                entity: "file",
                id: resolved.display().to_string(),
            },
            _ => ToolError::Io(format!("{}: {e}", resolved.display())),
        })?;
        let workspace = std::fs::canonicalize(ctx.workspace.root())
            .map_err(|e| ToolError::Io(format!("workspace root: {e}")))?;
        if !abs.starts_with(&workspace) {
            return Err(rejected(input, "path escapes the workspace"));
        }
        if !self.roots.is_empty() && !self.roots.iter().any(|r| abs.starts_with(r)) {
            return Err(rejected(
                input,
                "path is outside the folders configured for reverse-engineering tools",
            ));
        }
        let meta = std::fs::metadata(&abs)
            .map_err(|e| ToolError::Io(format!("{}: {e}", resolved.display())))?;
        if !meta.is_file() {
            return Err(ToolError::InvalidArguments(format!(
                "{} is not a regular file",
                resolved.display()
            )));
        }
        Ok(Target {
            abs,
            display: resolved.display().to_string(),
            len: meta.len(),
        })
    }

    /// The whole file, refusing anything above the size cap.
    pub fn read_all(&self, t: &Target) -> Result<Vec<u8>, ToolError> {
        let cap = self.limits.max_file_bytes;
        let mut file = open(t)?;
        let len = file
            .metadata()
            .map_err(|e| ToolError::Io(format!("{}: {e}", t.display)))?
            .len();
        if len > cap {
            return Err(too_big(t, len, cap));
        }
        let mut buf = Vec::with_capacity(len as usize);
        (&mut file)
            .take(cap + 1)
            .read_to_end(&mut buf)
            .map_err(|e| ToolError::Io(format!("{}: {e}", t.display)))?;
        if buf.len() as u64 > cap {
            // The file grew between the size check and the read.
            return Err(too_big(t, buf.len() as u64, cap));
        }
        Ok(buf)
    }

    /// At most `len` bytes starting at `offset` (fewer at the end of the file).
    pub fn read_range(&self, t: &Target, offset: u64, len: usize) -> Result<Vec<u8>, ToolError> {
        let mut file = open(t)?;
        file.seek(SeekFrom::Start(offset))
            .map_err(|e| ToolError::Io(format!("{}: {e}", t.display)))?;
        let mut buf = Vec::with_capacity(len);
        file.take(len as u64)
            .read_to_end(&mut buf)
            .map_err(|e| ToolError::Io(format!("{}: {e}", t.display)))?;
        Ok(buf)
    }
}

fn open(t: &Target) -> Result<File, ToolError> {
    File::open(&t.abs).map_err(|e| ToolError::Io(format!("{}: {e}", t.display)))
}

fn too_big(t: &Target, len: u64, cap: u64) -> ToolError {
    ToolError::PolicyDenied(format!(
        "{} is {len} bytes; reverse-engineering tools read at most {cap} bytes per file \
         (re.hexdump can still show a range of it)",
        t.display
    ))
}
