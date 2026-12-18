//! The check plan: the ordered list of local checks that mirror a
//! repository's CI and CONTRIBUTING instructions. Owner-editable, stored per
//! repository. A plan is never executed by this crate: each step becomes a
//! `shell.run` call on the existing approval-gated command path (see
//! WIRING.md), so the owner sees and approves the exact command.

mod build;
mod invoke;

pub use build::{PlanInputs, build_plan};
pub use invoke::{BuildEnv, InvocationShape, ShellRunCall};

use crate::error::{KitResult, ProjectKitError};
use crate::source::{HostOs, SourceRef};
use crate::workflow::{CiPrereq, SkippedCi};
use globset::{Glob, GlobSetBuilder};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};

/// Current plan format.
pub const PLAN_VERSION: u32 = 1;
pub const MAX_STEPS: usize = 60;
pub const MAX_COMMAND_CHARS: usize = 8000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StepShell {
    /// No shell: a simple command line run by `shell.run` directly.
    Direct,
    Pwsh,
    PowerShell,
    Bash,
    Sh,
    Cmd,
}

impl StepShell {
    pub fn from_ci(shell: &str) -> Option<Self> {
        match shell
            .trim()
            .split_whitespace()
            .next()
            .unwrap_or("")
            .to_ascii_lowercase()
            .as_str()
        {
            "pwsh" => Some(Self::Pwsh),
            "powershell" => Some(Self::PowerShell),
            "bash" => Some(Self::Bash),
            "sh" => Some(Self::Sh),
            "cmd" => Some(Self::Cmd),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StepKind {
    Format,
    Lint,
    Build,
    Test,
    Validate,
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "when", rename_all = "snake_case")]
pub enum Trigger {
    Always,
    /// Only when a changed path matches one of these globs.
    PathsChanged {
        globs: Vec<String>,
    },
    /// Only when the owner or employee chooses to run it.
    Manual,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckStep {
    /// Stable within the plan (`check-1`, ...).
    pub id: String,
    pub title: String,
    /// The command exactly as the repository wrote it (after matrix substitution).
    pub command: String,
    pub shell: StepShell,
    pub env: BTreeMap<String, String>,
    /// Repository-relative working directory.
    pub working_directory: Option<String>,
    pub trigger: Trigger,
    pub kind: StepKind,
    pub enabled: bool,
    /// Why a person should look at this step before it runs (it is disabled until then).
    pub needs_review: Option<String>,
    /// Every place the step comes from; shown as "derived from file:line".
    pub sources: Vec<SourceRef>,
    /// Arguments after `--` of a test command (`--test-threads=1`), kept as written.
    pub test_args: Vec<String>,
}

impl CheckStep {
    pub fn derived_from(&self) -> Vec<String> {
        self.sources.iter().map(SourceRef::derived_from).collect()
    }

    /// Whether the step applies to a change touching `changed` paths.
    pub fn applies_to(&self, changed: &[String]) -> KitResult<bool> {
        match &self.trigger {
            Trigger::Always => Ok(true),
            Trigger::Manual => Ok(false),
            Trigger::PathsChanged { globs } => {
                let mut b = GlobSetBuilder::new();
                for g in globs {
                    b.add(Glob::new(g).map_err(|e| {
                        ProjectKitError::Invalid(format!(
                            "step {}: path pattern {g:?}: {e}",
                            self.id
                        ))
                    })?);
                }
                let set = b
                    .build()
                    .map_err(|e| ProjectKitError::Invalid(e.to_string()))?;
                Ok(changed.iter().any(|p| set.is_match(p.replace('\\', "/"))))
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckPlan {
    pub version: u32,
    pub host: HostOs,
    pub steps: Vec<CheckStep>,
    /// What CI sets up before its commands (SDKs, Rust components).
    pub prerequisites: Vec<CiPrereq>,
    /// CI jobs, steps and workflows left out, and why.
    pub skipped: Vec<SkippedCi>,
    /// Problems met while building the plan.
    pub notes: Vec<String>,
}

impl CheckPlan {
    /// Enabled steps that apply to a change touching `changed`, in plan order.
    pub fn steps_for(&self, changed: &[String]) -> KitResult<Vec<&CheckStep>> {
        let mut out = Vec::new();
        for s in self.steps.iter().filter(|s| s.enabled) {
            if s.applies_to(changed)? {
                out.push(s);
            }
        }
        Ok(out)
    }

    /// Test-runner flags the plan's test steps pass (`--test-threads=1`).
    pub fn required_test_args(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for s in self
            .steps
            .iter()
            .filter(|s| s.enabled && s.kind == StepKind::Test)
        {
            for a in &s.test_args {
                if !out.contains(a) {
                    out.push(a.clone());
                }
            }
        }
        out
    }

    /// Check an owner-edited plan before it is stored.
    pub fn validate(&self) -> KitResult<()> {
        let bad = |m: String| Err(ProjectKitError::Invalid(m));
        if self.version != PLAN_VERSION {
            return bad(format!("plan version {} is not supported", self.version));
        }
        if self.steps.len() > MAX_STEPS {
            return bad(format!("a plan has at most {MAX_STEPS} steps"));
        }
        let mut ids = HashSet::new();
        for s in &self.steps {
            if s.id.trim().is_empty() || s.id.len() > 64 || !ids.insert(s.id.as_str()) {
                return bad(format!(
                    "step id {:?} is empty, too long or used twice",
                    s.id
                ));
            }
            if s.command.trim().is_empty() || s.command.len() > MAX_COMMAND_CHARS {
                return bad(format!(
                    "step {}: the command is empty or longer than {MAX_COMMAND_CHARS} characters",
                    s.id
                ));
            }
            if s.command.contains('\0') {
                return bad(format!(
                    "step {}: the command contains a NUL character",
                    s.id
                ));
            }
            for (k, v) in &s.env {
                if !invoke::valid_env_name(k) {
                    return bad(format!(
                        "step {}: {k:?} is not a valid environment variable name",
                        s.id
                    ));
                }
                invoke::check_env_value(k, v)?;
            }
            if let Some(wd) = &s.working_directory {
                if !invoke::safe_relative(wd) {
                    return bad(format!(
                        "step {}: working directory {wd:?} must stay inside the repository",
                        s.id
                    ));
                }
            }
            s.applies_to(&[])?;
        }
        Ok(())
    }
}
