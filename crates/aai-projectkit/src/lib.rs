//! AmericanAI project kit: making work on a large, real repository easy and
//! correct for AI employees.
//!
//! - [`detect`]: a [`ProjectProfile`] of a checkout (languages and
//!   toolchains, target branch, commit convention, PR templates, CODEOWNERS,
//!   licence per folder) from its files and read-only git facts.
//! - [`workflow`] + [`plan`]: GitHub Actions workflows and CONTRIBUTING
//!   commands merged into an ordered, owner-editable [`CheckPlan`]; every
//!   step says which file and line it was derived from. Nothing is executed
//!   here: steps become `shell.run` calls on the approval-gated command path.
//! - [`prereq`]: are cargo/rustc, the .NET SDK, Node, pwsh and git present,
//!   in plain words; [`install`]: the owner-requested install flow with fixed
//!   winget recipes.
//! - [`helper`]: Claude Code, Codex CLI and Git, installed or updated after
//!   the owner's click, without a company or an employee.
//! - [`rules`], [`commit`], [`prbody`]: the fenced rules pack for employees,
//!   a commit-message validator, and PR bodies with a "How I tested" section
//!   from recorded checks.
//! - [`agentfiles`]: the repository's AGENTS.md, CLAUDE.md, Copilot and
//!   Cursor rules and `.agents/skills` listing, fenced as untrusted project
//!   notes for a run's instructions.
//! - [`buildres`]: shared build folder, concurrent-build limit and free-disk
//!   guard for huge workspaces.
//! - [`actions`]: the owner's approved setup script and commands, pinned by
//!   hash, and their runs (migration `0101_repo_actions.sql`).
//! - [`testruns`]: which commands run tests, what the tools report, and the
//!   recorded test runs (migration `0121_testing.sql`).
//! - [`store`]: persistence (migration `0045_project_profiles.sql`).
//!
//! Repository content is untrusted throughout: it is parsed or fenced as
//! data, never followed as instructions. See `WIRING.md` for how the app and
//! the workforce use this crate.

// A test-profile build changes where secrets go and what the app may find;
// it is for debug builds only and must never reach a release.
#[cfg(all(feature = "test-profile", not(debug_assertions)))]
compile_error!("test-profile is for debug builds only; a release must never contain it");

pub mod actions;
pub mod agentfiles;
pub mod buildres;
pub mod commit;
pub mod detect;
pub mod error;
pub mod helper;
pub mod install;
pub mod plan;
pub mod prbody;
pub mod prereq;
pub mod profile;
pub mod rules;
pub mod source;
pub mod store;
pub mod testruns;
pub mod workflow;

pub use agentfiles::{
    AGENT_NOTES_BEGIN, AGENT_NOTES_END, AgentFileKind, AgentFileUse, AgentNotes, AgentNotesConfig,
    RepoSkill, collect_agent_notes,
};
pub use buildres::{
    BuildGate, BuildPermit, BuildSettings, DiskSpace, SystemDiskSpace, check_free_space,
    ensure_test_flags,
};
pub use commit::{CommitCheck, validate_commit_message};
pub use detect::{Detection, DocCommand, GitFacts, detect_project, read_git_facts};
pub use error::{KitResult, ProjectKitError};
pub use plan::{BuildEnv, CheckPlan, CheckStep, ShellRunCall, StepKind, StepShell, Trigger};
pub use prbody::{CheckStatus, RecordedCheck, how_i_tested, pr_body};
pub use prereq::{PrereqReport, PrereqStatus, Prober, SystemProber, check_prerequisites};
pub use profile::ProjectProfile;
pub use rules::{PROJECT_RULES_BEGIN, PROJECT_RULES_END, RulesPack, render_rules_pack};
pub use source::{HostOs, SourceRef, Sourced};
pub use store::{PlanRecord, ProfileRecord, ProjectStore};
pub use workflow::{CiPrereq, CiStep, PrereqKind, WorkflowReport, parse_workflow};
