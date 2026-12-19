//! AmericanAI code navigation for large, multi-language worktrees.
//!
//! AI employees working on a repository such as a Rust workspace with Lua
//! game scripts, C# services and web front-ends should not spend tokens
//! reading whole files to find their way. This crate gives them:
//!
//! * an **incremental index** of a worktree ([`CodeIndex`]): `.gitignore`
//!   respected (nested files and negations included), `target/`,
//!   `node_modules/` and `.git/` never entered, binaries, sensitive files
//!   and oversized files skipped; only files whose size or mtime changed are
//!   read again, and only files whose content hash changed are re-extracted.
//!   The index is one JSON file in a cache directory the caller chooses;
//! * **approximate symbol extraction** ([`symbols`]) with line-based
//!   patterns for Rust, Lua (FiveM/CitizenFX registrations included), C#,
//!   JavaScript/TypeScript, Python and PowerShell;
//! * a bounded **repo map** ([`build_repo_map`]) for an employee's context,
//!   fenced as untrusted with [`fence_map`];
//! * five read-only, Low-risk **tools**: `code.map`, `code.symbols`,
//!   `code.outline`, `code.grep` and `code.read_range`
//!   ([`register_code_tools`]). Every tool resolves paths through the run's
//!   [`aai_tools::Workspace`] (no `..`, no links out, sensitive files need
//!   `fs.sensitive`), requires the run's workspace to lie inside one of the
//!   configured roots, bounds its output and marks it untrusted so the
//!   gatekeeper fences it.

pub mod gitignore;
pub mod index;
pub mod lang;
mod packages;
pub mod query;
pub mod repomap;
pub mod symbols;
pub mod tools;
pub mod walk;

pub use index::{CodeIndex, FileEntry, IndexError, IndexOptions, RefreshStats};
pub use lang::Lang;
pub use query::{GrepQuery, GrepResult, SymbolHit, SymbolQuery, grep, search_symbols};
pub use repomap::{Package, RepoMap, RepoMapOptions, build_repo_map, fence_map};
pub use symbols::{Symbol, SymbolKind, extract};
pub use tools::CodeTools;

use aai_tools::{Tool, ToolError, ToolRegistry};
use std::path::PathBuf;
use std::sync::Arc;

/// Permission strings required by the code tools.
pub mod perm {
    /// Every `code.*` tool: read-only code navigation (Low risk).
    pub const CODE_READ: &str = "code.read";
}

/// Ids of every tool [`register_code_tools`] registers, in order.
pub const TOOL_IDS: [&str; 5] = [
    "code.map",
    "code.symbols",
    "code.outline",
    "code.grep",
    "code.read_range",
];

/// Register the code tools with default [`IndexOptions`].
///
/// `roots`: directories the indexed worktrees must lie in (canonicalised
/// here, so they must exist), typically the folder holding every company
/// workspace or agent worktree. A run's own workspace is always the
/// boundary for paths; an empty `roots` makes it the only one.
///
/// `cache_dir`: where index files are kept (one per worktree, named by a
/// hash of its root). Created on first use.
pub fn register_code_tools(
    registry: &mut ToolRegistry,
    roots: &[PathBuf],
    cache_dir: PathBuf,
) -> Result<Vec<String>, ToolError> {
    register_code_tools_with(registry, roots, cache_dir, IndexOptions::default())
}

/// [`register_code_tools`] with explicit index limits.
pub fn register_code_tools_with(
    registry: &mut ToolRegistry,
    roots: &[PathBuf],
    cache_dir: PathBuf,
    options: IndexOptions,
) -> Result<Vec<String>, ToolError> {
    let shared = CodeTools::new(roots, cache_dir, options)?;
    let tools: Vec<Arc<dyn Tool>> = vec![
        Arc::new(tools::CodeMap::new(shared.clone())),
        Arc::new(tools::CodeSymbols::new(shared.clone())),
        Arc::new(tools::CodeOutline::new(shared.clone())),
        Arc::new(tools::CodeGrep::new(shared.clone())),
        Arc::new(tools::CodeReadRange::new(shared)),
    ];
    let mut ids = Vec::with_capacity(tools.len());
    for tool in tools {
        let id = tool.descriptor().id.clone();
        registry.register_arc(tool)?;
        ids.push(id);
    }
    Ok(ids)
}
