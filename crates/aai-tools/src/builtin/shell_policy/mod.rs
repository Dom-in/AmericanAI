//! Command policy for `shell.run`: which commands are routine, which need a
//! person's approval, which need the High-risk unrestricted permission, and
//! which never run.
//!
//! The stance is *deny by default*: a command is routine (Medium risk, runs
//! without asking under the default approval policy) only when it is
//! positively known not to execute code the employee could have written or
//! downloaded. Building, testing or running a project, installing packages,
//! running an interpreter on a file or module: all of these execute arbitrary
//! code as the user, so they are High risk and held for a person
//! ([`CommandClass::NeedsApproval`]). Arbitrary programs, shell scripts,
//! inline code, global installs, publishing and credential changes
//! additionally need the `shell.unrestricted` permission
//! ([`CommandClass::Unrestricted`]).
//!
//! Some project files turn otherwise inert commands into code execution
//! (`.cargo/config.toml` aliases and wrappers, a `rust-toolchain.toml` naming
//! a toolchain by path, a `global.json` with SDK paths, a `packageManager`
//! URL for corepack). [`ProjectFacts`] records them for the directories a
//! command would read, and their presence makes the command need approval.

use serde::{Deserialize, Serialize};

mod args;
mod classify;
mod defaults;
pub mod destructive;
mod facts;

pub use args::{normalise_program, points_outside};
pub use classify::simple_command;
pub use destructive::{DestructiveFinding, DestructiveKind};
pub use facts::ProjectFacts;

/// Which uses of an allowlisted program are routine (Medium risk). Every
/// other use of it needs approval.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Routine {
    /// Only a lone [`ProgramRule::info_args`] query such as `--version`.
    #[default]
    InfoOnly,
    /// The first argument (after an optional `+toolchain`) is one of these
    /// subcommands. A leading flag makes the subcommand ambiguous and is not routine.
    Subcommands(Vec<String>),
    /// Any arguments, subject to the generic checks (paths outside the
    /// workspace, approval flags, project hazards). Only for programs that
    /// never execute project code, such as `rustfmt`.
    Any,
}

/// How one allowlisted program may be used.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProgramRule {
    /// Program name without extension, lowercase (`cargo`).
    pub program: String,
    /// When set, the first argument must be one of these (e.g. git's
    /// read-only subcommands); anything else needs the unrestricted permission.
    pub allowed_subcommands: Option<Vec<String>>,
    /// Subcommands that make the call unrestricted (install, publish, login...).
    pub elevated_subcommands: Vec<String>,
    /// Arguments that make the call unrestricted wherever they appear (inline
    /// code, global installs, redirected output). `--flag` also matches
    /// `--flag=value`; a short flag (`-c`) also matches its joined form (`-cprint(1)`).
    pub elevated_args: Vec<String>,
    /// Which uses are routine; everything else needs approval.
    #[serde(default)]
    pub routine: Routine,
    /// A call consisting of exactly one of these arguments is routine.
    #[serde(default = "default_info_args")]
    pub info_args: Vec<String>,
    /// When set, every flag of a routine call must be one of these (exact, or
    /// `--flag=value`); any other flag needs approval.
    #[serde(default)]
    pub routine_flags: Option<Vec<String>>,
    /// Flags that make an otherwise routine call need approval.
    #[serde(default)]
    pub approval_args: Vec<String>,
}

fn default_info_args() -> Vec<String> {
    to_strings(&["--version", "--help"])
}

fn to_strings(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| (*s).to_string()).collect()
}

impl ProgramRule {
    fn new(program: &str) -> Self {
        Self {
            program: program.to_string(),
            allowed_subcommands: None,
            elevated_subcommands: Vec::new(),
            elevated_args: Vec::new(),
            routine: Routine::InfoOnly,
            info_args: default_info_args(),
            routine_flags: None,
            approval_args: Vec::new(),
        }
    }

    fn only(mut self, subcommands: &[&str]) -> Self {
        self.allowed_subcommands = Some(to_strings(subcommands));
        self
    }

    fn elevate_subcommands(mut self, subcommands: &[&str]) -> Self {
        self.elevated_subcommands = to_strings(subcommands);
        self
    }

    fn elevate_args(mut self, args: &[&str]) -> Self {
        self.elevated_args = to_strings(args);
        self
    }

    fn routine(mut self, routine: Routine) -> Self {
        self.routine = routine;
        self
    }

    fn routine_subcommands(self, subcommands: &[&str]) -> Self {
        self.routine(Routine::Subcommands(to_strings(subcommands)))
    }

    fn info(mut self, args: &[&str]) -> Self {
        self.info_args = to_strings(args);
        self
    }

    fn flags(mut self, flags: &[&str]) -> Self {
        self.routine_flags = Some(to_strings(flags));
        self
    }

    fn approve_args(mut self, args: &[&str]) -> Self {
        self.approval_args = to_strings(args);
        self
    }
}

/// The verdict on one command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CommandClass {
    /// Routine developer command that executes no project or downloaded
    /// code: Medium risk, needs only `shell.run`.
    Allowlisted,
    /// A known developer tool used in a way that can execute code the
    /// employee wrote or downloaded (build, test, run, install...): High
    /// risk, so it is held for a person under the default approval policy.
    NeedsApproval { reason: String },
    /// Anything else: High risk, additionally needs `shell.unrestricted`.
    Unrestricted { reason: String },
    /// Never runs, whatever permissions are held.
    Denied { reason: String },
}

/// Cargo subcommands that compile and run project code (build scripts,
/// proc macros, tests). Routine only when the owner set
/// [`ShellPolicy::trust_project_builds`].
pub const PROJECT_BUILD_SUBCOMMANDS: &[&str] = &["build", "check", "clippy", "test", "doc"];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShellPolicy {
    pub allowed: Vec<ProgramRule>,
    /// Program names (lowercase, no extension) that are refused outright.
    pub denied_programs: Vec<String>,
    pub default_timeout_secs: u64,
    pub max_timeout_secs: u64,
    /// Cap on captured bytes per output stream.
    pub max_output_bytes: usize,
    /// Owner opt-in: treat compiling and testing the project with cargo
    /// ([`PROJECT_BUILD_SUBCOMMANDS`], and the `cargo.build`/`cargo.test`/
    /// `cargo.clippy` tools) as routine. Off by default, because a build
    /// runs `build.rs` scripts and proc macros - the employee's own and those
    /// of any dependency it adds - and a test run executes the tests it wrote.
    #[serde(default)]
    pub trust_project_builds: bool,
}

#[cfg(test)]
mod tests;
