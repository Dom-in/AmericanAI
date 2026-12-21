//! Local Git: a typed async wrapper over the installed `git` executable.
//!
//! Decision: drive the CLI rather than link libgit2. The CLI needs no native
//! build step on Windows, behaves exactly like the git the user already has
//! (attributes, line-ending and worktree handling, credential setup; hooks are
//! deliberately disabled),
//! and supports every operation used here; libgit2 lags on worktrees and
//! porcelain behaviour and would add a C toolchain dependency.
//!
//! Guarantees of this layer:
//! - every command names its working directory explicitly (`-C <dir>`); the
//!   process's current directory is never relied on;
//! - commands are non-interactive (`GIT_TERMINAL_PROMPT=0`, no askpass, no
//!   editor) and time out;
//! - failures are structured ([`crate::GitError::Command`] with exit code and stderr);
//! - repository-controlled code never runs: hooks (directory, `core.hooksPath`
//!   and config-defined), fsmonitor, `ext::`/`fd::` transports and submodule
//!   recursion are disabled on every command;
//! - credentials reach git through a one-shot helper scoped to one host, never
//!   through an argument or an inherited environment variable, are withheld
//!   from repositories whose own config could run code or redirect the
//!   connection, and are redacted from anything captured.

mod cli;
mod diff;
mod gate;
mod repo;
mod repo_config;
mod status;

pub use cli::{GitAuth, GitCli, SSH_REMOTE_REFUSED, is_ssh_remote};
pub use diff::{
    ChangeKind, ChangedFile, Diff, DiffOptions, DiffTarget, FileStat, PatchFile, parse_patch,
};
pub use gate::{GitGate, GitHold};
pub use repo::{
    Branch, CloneOptions, Commit, Identity, MergeOptions, MergeOutcome, PushOptions, RebaseOutcome,
    Repo, TreeEntry, WorktreeInfo,
};
pub use status::{BranchStatus, EntryKind, FileState, Status, StatusEntry, parse_porcelain_v2};

/// Refuse names git would read as an option, a range or several arguments.
pub(crate) fn check_branch_name(name: &str) -> crate::error::GitResult<()> {
    cli::check_ref(name, "branch")
}
