//! What a skill needs from the machine it runs on, and whether this machine has it.
//!
//! Requirements are declared in the `metadata` map of `SKILL.md` (the
//! specification's place for client-specific properties), so a skill stays a
//! valid Agent Skill in strict mode:
//!
//! ```yaml
//! metadata:
//!   requires-bins: "git rg"          # programs that must be on PATH
//!   requires-env: "GITHUB_TOKEN"     # environment variable NAMES, never values
//!   requires-os: "windows linux"     # any of: windows, macos, linux
//! ```
//!
//! Lists are separated by commas and/or whitespace. A declaration that cannot
//! be checked (a path instead of a program name, `NAME=value`, an unknown
//! operating system) is reported as unmet with the reason, never ignored.
//! Checking never reads or reports the value of an environment variable: only
//! whether it is set and non-empty.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;

/// Metadata key listing programs that must be on PATH.
pub const REQUIRES_BINS: &str = "requires-bins";
/// Metadata key listing environment variable names that must be set.
pub const REQUIRES_ENV: &str = "requires-env";
/// Metadata key listing the operating systems the skill works on.
pub const REQUIRES_OS: &str = "requires-os";
/// Operating systems a skill may name, as `std::env::consts::OS` spells them.
pub const KNOWN_OS: [&str; 3] = ["windows", "macos", "linux"];

const MAX_ENTRIES: usize = 32;
const MAX_NAME: usize = 64;
const MAX_ENV_NAME: usize = 128;

/// Requirements declared by one skill.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Requirements {
    pub programs: Vec<String>,
    pub env_vars: Vec<String>,
    /// Empty means any operating system.
    pub os: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RequirementKind {
    Program,
    EnvVar,
    Os,
    /// The declaration itself is malformed, so it cannot be checked.
    Declaration,
}

/// One requirement this machine does not meet, and why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Unmet {
    pub kind: RequirementKind,
    pub name: String,
    pub reason: String,
}

/// The result of checking one skill: `satisfied` is false whenever `unmet` is not empty.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RequirementReport {
    pub requirements: Requirements,
    pub satisfied: bool,
    pub unmet: Vec<Unmet>,
}

fn split(value: &str) -> impl Iterator<Item = &str> {
    value
        .split(|c: char| c == ',' || c.is_whitespace())
        .filter(|s| !s.is_empty())
}

fn declaration(name: &str, reason: String) -> Unmet {
    Unmet {
        kind: RequirementKind::Declaration,
        name: name.chars().filter(|c| !c.is_control()).take(80).collect(),
        reason,
    }
}

/// Why `name` is not a usable program name, if it is not.
pub fn program_problem(name: &str) -> Option<String> {
    if name.len() > MAX_NAME {
        return Some(format!("program names are at most {MAX_NAME} characters"));
    }
    if name.contains(['/', '\\', ':']) {
        return Some("give the program's name, not a path to it".into());
    }
    if name.starts_with('.')
        || !name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | '+'))
    {
        return Some(
            "program names may only contain ASCII letters, digits, '.', '-', '_' and '+' and must not start with '.'"
                .into(),
        );
    }
    None
}

/// Why `name` is not a usable environment variable name, if it is not.
pub fn env_name_problem(name: &str) -> Option<String> {
    if name.contains('=') {
        return Some("declares a value; only the variable's name may be declared".into());
    }
    if name.len() > MAX_ENV_NAME {
        return Some(format!(
            "variable names are at most {MAX_ENV_NAME} characters"
        ));
    }
    let mut chars = name.chars();
    let first_ok = chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_');
    if !first_ok || !chars.all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return Some(
            "variable names are ASCII letters, digits and '_', not starting with a digit".into(),
        );
    }
    None
}

/// Checks one declared entry; `Some(reason)` when it is malformed.
type ProblemFn = fn(&str) -> Option<String>;

impl Requirements {
    pub fn is_empty(&self) -> bool {
        self.programs.is_empty() && self.env_vars.is_empty() && self.os.is_empty()
    }

    /// Read the declarations from a skill's metadata. Malformed entries are
    /// returned as [`RequirementKind::Declaration`] problems and left out.
    pub fn from_metadata(metadata: &BTreeMap<String, String>) -> (Self, Vec<Unmet>) {
        let mut req = Self::default();
        let mut problems = Vec::new();
        let lists: [(&str, &mut Vec<String>, ProblemFn); 3] = [
            (REQUIRES_BINS, &mut req.programs, program_problem),
            (REQUIRES_ENV, &mut req.env_vars, env_name_problem),
            (REQUIRES_OS, &mut req.os, |os: &str| {
                (!KNOWN_OS.contains(&os)).then(|| {
                    format!(
                        "unknown operating system; use one of {}",
                        KNOWN_OS.join(", ")
                    )
                })
            }),
        ];
        for (key, out, problem) in lists {
            let Some(value) = metadata.get(key) else {
                continue;
            };
            for (i, item) in split(value).enumerate() {
                if i >= MAX_ENTRIES {
                    problems.push(declaration(
                        key,
                        format!("more than {MAX_ENTRIES} entries; the rest were not read"),
                    ));
                    break;
                }
                let item = if key == REQUIRES_OS {
                    item.to_ascii_lowercase()
                } else {
                    item.to_string()
                };
                match problem(&item) {
                    Some(reason) => problems.push(declaration(&item, format!("{key}: {reason}"))),
                    None if !out.contains(&item) => out.push(item),
                    None => {}
                }
            }
        }
        (req, problems)
    }

    /// Check every entry; returns an error naming the first malformed one.
    pub fn validate(&self) -> Result<(), String> {
        let checks: [(&str, &Vec<String>, ProblemFn); 3] = [
            (REQUIRES_BINS, &self.programs, program_problem),
            (REQUIRES_ENV, &self.env_vars, env_name_problem),
            (REQUIRES_OS, &self.os, |os: &str| {
                (!KNOWN_OS.contains(&os)).then(|| "unknown operating system".to_string())
            }),
        ];
        for (key, list, problem) in checks {
            if list.len() > MAX_ENTRIES {
                return Err(format!("{key}: at most {MAX_ENTRIES} entries"));
            }
            for item in list {
                if let Some(reason) = problem(item) {
                    return Err(format!("{key} {item:?}: {reason}"));
                }
            }
        }
        Ok(())
    }

    /// Write the declarations into a metadata map (keys are removed when a list is empty).
    pub fn write_metadata(&self, metadata: &mut BTreeMap<String, String>) {
        for (key, list) in [
            (REQUIRES_BINS, &self.programs),
            (REQUIRES_ENV, &self.env_vars),
            (REQUIRES_OS, &self.os),
        ] {
            if list.is_empty() {
                metadata.remove(key);
            } else {
                metadata.insert(key.to_string(), list.join(" "));
            }
        }
    }
}

/// Whether an environment variable is usable. Carries no value on purpose.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EnvState {
    Set,
    Empty,
    Missing,
}

/// The machine facts a requirement check needs. Replaceable in tests.
pub trait HostProbe: Send + Sync {
    /// `std::env::consts::OS` spelling.
    fn os(&self) -> String;
    fn has_program(&self, name: &str) -> bool;
    fn env_state(&self, name: &str) -> EnvState;
}

/// The real machine: PATH (with PATHEXT on Windows), the process environment and the build's OS.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemHost;

fn is_runnable(path: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.is_file() && meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        meta.is_file()
    }
}

impl HostProbe for SystemHost {
    fn os(&self) -> String {
        std::env::consts::OS.to_string()
    }

    fn has_program(&self, name: &str) -> bool {
        if program_problem(name).is_some() {
            return false;
        }
        let Some(path) = std::env::var_os("PATH") else {
            return false;
        };
        let mut names = vec![name.to_string()];
        if cfg!(windows) {
            let exts = std::env::var("PATHEXT").unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD".into());
            names.extend(
                exts.split(';')
                    .filter(|e| !e.is_empty())
                    .map(|e| format!("{name}{}", e.to_ascii_lowercase())),
            );
        }
        std::env::split_paths(&path)
            .filter(|dir| dir.is_absolute())
            .any(|dir| names.iter().any(|n| is_runnable(&dir.join(n))))
    }

    fn env_state(&self, name: &str) -> EnvState {
        match std::env::var_os(name) {
            None => EnvState::Missing,
            Some(v) if v.is_empty() => EnvState::Empty,
            Some(_) => EnvState::Set,
        }
    }
}

/// Check declared requirements against `host`. `declaration_problems` (from
/// [`Requirements::from_metadata`]) are reported first.
pub fn check(
    requirements: Requirements,
    declaration_problems: Vec<Unmet>,
    host: &dyn HostProbe,
) -> RequirementReport {
    let mut unmet = declaration_problems;
    let os = host.os();
    if !requirements.os.is_empty() && !requirements.os.contains(&os) {
        unmet.push(Unmet {
            kind: RequirementKind::Os,
            name: os.clone(),
            reason: format!(
                "works on {} only; this computer runs {os}",
                requirements.os.join(", ")
            ),
        });
    }
    for program in &requirements.programs {
        if !host.has_program(program) {
            unmet.push(Unmet {
                kind: RequirementKind::Program,
                name: program.clone(),
                reason: format!("`{program}` was not found on PATH"),
            });
        }
    }
    for var in &requirements.env_vars {
        let reason = match host.env_state(var) {
            EnvState::Set => continue,
            EnvState::Empty => format!("environment variable {var} is set but empty"),
            EnvState::Missing => format!("environment variable {var} is not set"),
        };
        unmet.push(Unmet {
            kind: RequirementKind::EnvVar,
            name: var.clone(),
            reason,
        });
    }
    RequirementReport {
        satisfied: unmet.is_empty(),
        requirements,
        unmet,
    }
}

#[cfg(test)]
#[path = "requirements_tests.rs"]
mod tests;
