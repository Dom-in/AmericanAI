//! AmericanAI reverse-engineering tools: read-only, static analysis of
//! binaries, file formats and archives for the Reverse Engineer job.
//!
//! Every tool here only *reads* bytes and describes them. None executes,
//! loads (as a library or image), installs, unpacks or writes anything, and
//! none starts a process. External disassemblers and decompilers (Ghidra,
//! radare2, ILSpy, jadx) are only *detected* by `re.tools_detect`, by
//! looking for their files; see the crate README for how wrappers would run
//! them later through the approval-gated shell path.
//!
//! Safety, enforced in code by every tool:
//!
//! * **Paths** go through the run's [`aai_tools::Workspace`]
//!   (`resolve_checked`: no `..`, no absolute paths outside, no drive
//!   changes, ADS, device names or links that leave the root, sensitive
//!   files need `fs.sensitive`), and the resolved, canonical target must also
//!   lie inside one of the roots given to [`register_re_tools`].
//! * **Size caps**: inputs larger than [`ReLimits::max_file_bytes`] are refused;
//!   every listing is bounded and says when it was cut.
//! * **Untrusted output**: every result is marked untrusted, so the
//!   gatekeeper fences it with [`aai_tools::fence_untrusted`] before a model
//!   sees it. Strings from binaries can carry prompt injections.
//! * **Parse failures** of hostile or truncated files are tool errors, never panics.
//!
//! Entry point: [`register_re_tools`].

mod archive;
mod common;
mod diff;
mod entropy;
mod external;
mod guard;
mod headers;
mod hexdump;
mod identify;
mod strings;

pub use external::{ExternalTool, detect_external_tools};
pub use strings::{StringClass, classify};

use aai_core::id::{CompanyId, TaskId};
use aai_tools::{Tool, ToolError, ToolRegistry};
use guard::Guard;
use std::path::PathBuf;
use std::sync::Arc;

/// Permission strings required by the reverse-engineering tools.
pub mod perm {
    /// Every `re.*` tool: read-only static analysis of workspace files (Low risk).
    pub const RE_ANALYZE: &str = "re.analyze";
}

/// Ids of every tool [`register_re_tools`] registers, in registration order.
pub const TOOL_IDS: [&str; 8] = [
    "re.identify",
    "re.headers",
    "re.strings",
    "re.hexdump",
    "re.entropy",
    "re.diff",
    "re.archive_list",
    "re.tools_detect",
];

/// Input bounds shared by the tools.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReLimits {
    /// Largest file any tool reads in full. `re.hexdump` reads only its range
    /// and so may look into larger files.
    pub max_file_bytes: u64,
}

impl Default for ReLimits {
    fn default() -> Self {
        Self {
            max_file_bytes: 64 * 1024 * 1024,
        }
    }
}

/// The owner's recorded authorisation for analysing files, checked in code
/// for every file a `re.*` tool opens. The app implements it with
/// `aai_jobs::AuthorisationGate::check_target` (this crate does not depend on
/// aai-jobs). `target` is the workspace-relative path with forward slashes.
/// An `Err` carries the reason the model is shown; the file is not opened.
#[async_trait::async_trait]
pub trait TargetAuthoriser: Send + Sync {
    async fn authorise(
        &self,
        company: Option<CompanyId>,
        task: Option<TaskId>,
        target: &str,
    ) -> Result<(), String>;
}

/// Register the reverse-engineering tools.
///
/// `roots` are the directories the tools may read from, typically the
/// company workspace roots. Each must exist; they are canonicalised here. A
/// path must resolve inside the *run's* workspace (company isolation) and,
/// when `roots` is not empty, inside one of `roots` too. With an empty
/// `roots` the run's workspace is the only boundary.
///
/// Returns the ids registered ([`TOOL_IDS`]). Fails if a root cannot be
/// opened or an id is already taken.
pub fn register_re_tools(
    registry: &mut ToolRegistry,
    roots: &[PathBuf],
) -> Result<Vec<String>, ToolError> {
    register_re_tools_with(registry, roots, ReLimits::default())
}

/// [`register_re_tools`] with explicit limits.
pub fn register_re_tools_with(
    registry: &mut ToolRegistry,
    roots: &[PathBuf],
    limits: ReLimits,
) -> Result<Vec<String>, ToolError> {
    if limits.max_file_bytes == 0 {
        return Err(ToolError::Registration(
            "ReLimits.max_file_bytes must be greater than zero".into(),
        ));
    }
    register(registry, Guard::new(roots, limits)?)
}

/// [`register_re_tools_with`], and every file a tool opens must also pass
/// `authoriser` (the owner's recorded purpose and file list for the run's
/// task). This is what the app registers.
pub fn register_re_tools_authorised(
    registry: &mut ToolRegistry,
    roots: &[PathBuf],
    limits: ReLimits,
    authoriser: Arc<dyn TargetAuthoriser>,
) -> Result<Vec<String>, ToolError> {
    if limits.max_file_bytes == 0 {
        return Err(ToolError::Registration(
            "ReLimits.max_file_bytes must be greater than zero".into(),
        ));
    }
    register(
        registry,
        Guard::new(roots, limits)?.with_authoriser(authoriser),
    )
}

fn register(registry: &mut ToolRegistry, guard: Guard) -> Result<Vec<String>, ToolError> {
    let tools: Vec<Arc<dyn Tool>> = vec![
        Arc::new(identify::ReIdentify::new(guard.clone())),
        Arc::new(headers::ReHeaders::new(guard.clone())),
        Arc::new(strings::ReStrings::new(guard.clone())),
        Arc::new(hexdump::ReHexdump::new(guard.clone())),
        Arc::new(entropy::ReEntropy::new(guard.clone())),
        Arc::new(diff::ReDiff::new(guard.clone())),
        Arc::new(archive::ReArchiveList::new(guard)),
        Arc::new(external::ReToolsDetect::new()),
    ];
    let mut ids = Vec::with_capacity(tools.len());
    for tool in tools {
        let id = tool.descriptor().id.clone();
        registry.register_arc(tool)?;
        ids.push(id);
    }
    Ok(ids)
}
