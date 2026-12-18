//! The detected project profile: what a checked-out repository is made of and
//! how it asks to be contributed to. Everything here is DATA derived from
//! repository files (untrusted); it is shown to the owner and fenced before
//! any model sees it.

use crate::source::{SourceRef, Sourced};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectProfile {
    pub toolchains: Toolchains,
    pub branches: BranchInfo,
    pub commit_convention: CommitConvention,
    /// Pull-request template files, repository-relative.
    pub pr_templates: Vec<String>,
    pub codeowners: Option<CodeOwners>,
    pub licences: Vec<FolderLicence>,
    /// Contribution rules quoted from CONTRIBUTING (one change per PR, ...).
    pub contribution_rules: Vec<Sourced<String>>,
    /// Style rules quoted from CONTRIBUTING (formatting, "no gradients in resources/").
    pub style_rules: Vec<Sourced<String>>,
    /// Commands CONTRIBUTING gives for setting up (installs, clones). Shown to
    /// the owner; never part of the check plan.
    pub setup_commands: Vec<Sourced<String>>,
    /// The CONTRIBUTING file used, if any.
    pub contributing_file: Option<String>,
    /// Problems met while detecting (unreadable files, unparsable workflows).
    pub notes: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Toolchains {
    pub cargo: Option<CargoWorkspace>,
    /// Channel pinned by `rust-toolchain(.toml)`.
    pub rust_toolchain: Option<Sourced<String>>,
    pub dotnet: Option<DotnetInfo>,
    pub node: Vec<NodePackage>,
    /// Number of `.lua` files.
    pub lua_files: usize,
    pub python: Option<PythonInfo>,
    /// Dockerfiles and compose files.
    pub docker: Vec<String>,
    /// Number of `.ps1` / `.psm1` files.
    pub powershell_scripts: usize,
    /// The file walk stopped at its cap; counts are lower bounds.
    pub walk_capped: bool,
}

impl Toolchains {
    /// Short names of the languages found, for display.
    pub fn languages(&self) -> Vec<&'static str> {
        let mut out = Vec::new();
        if self.cargo.is_some() {
            out.push("Rust");
        }
        if self.dotnet.is_some() {
            out.push("C# / .NET");
        }
        if !self.node.is_empty() {
            out.push("JavaScript / Node");
        }
        if self.lua_files > 0 {
            out.push("Lua");
        }
        if self.python.is_some() {
            out.push("Python");
        }
        if self.powershell_scripts > 0 {
            out.push("PowerShell");
        }
        if !self.docker.is_empty() {
            out.push("Docker");
        }
        out
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CargoWorkspace {
    pub manifest: String,
    pub is_workspace: bool,
    /// Workspace members after expanding globs (1 for a single package).
    pub members: usize,
    /// `rust-version` (minimum supported Rust), if declared.
    pub rust_version: Option<String>,
    pub edition: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DotnetInfo {
    /// `.csproj` / `.fsproj` / `.sln` files (capped list).
    pub projects: Vec<String>,
    pub project_count: usize,
    pub target_frameworks: Vec<String>,
    /// SDK version pinned by `global.json`.
    pub global_json_sdk: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NodeManager {
    Npm,
    Pnpm,
    Yarn,
    Bun,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NodePackage {
    /// Directory of the `package.json`, repository-relative ("" for the root).
    pub dir: String,
    pub manager: NodeManager,
    /// `engines.node`, if declared.
    pub engines_node: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PythonInfo {
    /// Marker files found (`pyproject.toml`, `requirements.txt`, ...).
    pub markers: Vec<String>,
    pub py_files: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BranchInfo {
    /// The remote's default branch (`origin/HEAD`, or the connected repository's record).
    pub default_branch: Option<String>,
    /// Where CONTRIBUTING asks pull requests to go.
    pub contribution_branch: Option<Sourced<String>>,
}

impl BranchInfo {
    /// The branch agents' pull requests should target: the contribution
    /// branch when CONTRIBUTING names one, otherwise the default branch.
    pub fn target_branch(&self) -> Option<&str> {
        self.contribution_branch
            .as_ref()
            .map(|s| s.value.as_str())
            .or(self.default_branch.as_deref())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CommitStyle {
    /// `type(scope): what changed`.
    Conventional,
    /// No convention detected.
    #[default]
    Freeform,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScopeRule {
    #[default]
    Optional,
    /// The documented template shows a scope; a missing one is a warning.
    Expected,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommitConvention {
    pub style: CommitStyle,
    /// Template as documented, e.g. `type(scope): what changed`.
    pub template: Option<Sourced<String>>,
    /// Example as documented.
    pub example: Option<String>,
    pub scope: ScopeRule,
    /// Types seen in recent history and the documented example.
    pub types: Vec<String>,
    /// Share of recent commit subjects that follow the convention (0..=100).
    pub history_match_percent: Option<u8>,
    /// Why the style was chosen, in plain words.
    pub evidence: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CodeOwners {
    pub file: String,
    pub rules: Vec<CodeOwnerRule>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CodeOwnerRule {
    pub pattern: String,
    pub owners: Vec<String>,
    pub line: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FolderLicence {
    /// Folder, with a trailing slash ("" means the repository root).
    pub folder: String,
    /// Licence as written (`AGPL-3.0-or-later`, `MIT`).
    pub licence: String,
    pub source: SourceRef,
}
