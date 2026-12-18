//! Turning a plan step into the arguments of a `shell.run` call. The call
//! goes through the tool gatekeeper like any other: it is classified, held
//! for the owner's approval when it builds or tests code, confined to the
//! workspace, time-limited and audited. This module only writes arguments.
//!
//! `shell.run` takes no environment, so a step's `env:` becomes a prefix of
//! the script in the step's own shell, with each value quoted for that shell
//! (the approval card shows it verbatim).

use super::{CheckStep, StepShell};
use crate::error::{KitResult, ProjectKitError};
use crate::source::HostOs;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::PathBuf;

/// Per-run build environment from the repository's build settings.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BuildEnv {
    /// Shared cargo output folder (`CARGO_TARGET_DIR`) for every worktree of the repository.
    pub cargo_target_dir: Option<PathBuf>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InvocationShape {
    /// `{"command": ...}`: `shell.run` runs a simple line directly, anything else in its script host.
    Command,
    /// `{"program": ..., "args": [...]}`: a named shell with the script as one argument.
    Program,
}

/// Arguments for one `shell.run` call.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShellRunCall {
    pub step_id: String,
    pub shape: InvocationShape,
    /// The `shell.run` arguments object.
    pub args: Value,
    /// What the owner sees: the full script with its environment.
    pub preview: String,
}

pub(crate) fn valid_env_name(name: &str) -> bool {
    let mut chars = name.chars();
    matches!(chars.next(), Some(c) if c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
        && name.len() <= 128
}

/// A repository-relative path that cannot leave the repository.
pub(crate) fn safe_relative(path: &str) -> bool {
    let p = path.replace('\\', "/");
    !p.is_empty() && !p.starts_with('/') && !p.contains(':') && p.split('/').all(|seg| seg != "..")
}

/// Characters PowerShell reads as a single quote: ASCII `'` and the
/// typographic U+2018..U+201B. Each one must be doubled inside a quoted string.
const PWSH_QUOTES: [char; 5] = ['\'', '\u{2018}', '\u{2019}', '\u{201A}', '\u{201B}'];

/// A PowerShell single-quoted literal. Every quote character PowerShell
/// recognises is doubled (values containing them are refused earlier by
/// [`check_env_value`]; this is defence in depth).
fn pwsh_quote(v: &str) -> String {
    let mut out = String::with_capacity(v.len() + 2);
    out.push('\'');
    for c in v.chars() {
        if PWSH_QUOTES.contains(&c) {
            out.push(c);
        }
        out.push(c);
    }
    out.push('\'');
    out
}

/// Environment values come from repository files (untrusted). Refuse the
/// ones that a shell could read as something other than a plain value:
/// control characters (line breaks end a statement) and typographic quotes
/// (PowerShell treats them as quote characters).
pub(crate) fn check_env_value(name: &str, v: &str) -> KitResult<()> {
    if let Some(c) = v
        .chars()
        .find(|c| c.is_control() || PWSH_QUOTES[1..].contains(c))
    {
        return Err(ProjectKitError::Invalid(format!(
            "environment value of {name} contains {:?} (U+{:04X}), which a shell could read as code; edit the step to remove it",
            c, c as u32
        )));
    }
    Ok(())
}

fn sh_quote(v: &str) -> String {
    format!("'{}'", v.replace('\'', "'\\''"))
}

fn cmd_value(v: &str) -> KitResult<String> {
    if v.contains(['"', '%', '^', '&', '|', '<', '>', '\n', '\r']) {
        return Err(ProjectKitError::Invalid(format!(
            "environment value {v:?} cannot be passed safely to cmd"
        )));
    }
    Ok(v.to_string())
}

fn uses_cargo(cmd: &str) -> bool {
    cmd.split(|c: char| c.is_whitespace() || matches!(c, ';' | '&' | '|' | '(' | ')'))
        .any(|w| w == "cargo" || w == "cargo.exe")
}

impl CheckStep {
    /// The environment the step runs with: its own `env:` plus the shared
    /// cargo output folder when the command runs cargo.
    pub fn effective_env(&self, build: &BuildEnv) -> BTreeMap<String, String> {
        let mut env = self.env.clone();
        if let Some(dir) = &build.cargo_target_dir {
            if uses_cargo(&self.command) {
                env.insert("CARGO_TARGET_DIR".into(), dir.display().to_string());
            }
        }
        env
    }

    /// `shell.run` arguments for this step on `host`.
    pub fn shell_run_call(
        &self,
        host: HostOs,
        build: &BuildEnv,
        timeout_secs: Option<u64>,
    ) -> KitResult<ShellRunCall> {
        let env = self.effective_env(build);
        if let Some(k) = env.keys().find(|k| !valid_env_name(k)) {
            return Err(ProjectKitError::Invalid(format!(
                "{k:?} is not a valid environment variable name"
            )));
        }
        for (k, v) in &env {
            check_env_value(k, v)?;
        }
        let shell = match self.shell {
            StepShell::Direct if env.is_empty() => StepShell::Direct,
            StepShell::Direct if host == HostOs::Windows => StepShell::Pwsh,
            StepShell::Direct => StepShell::Sh,
            other => other,
        };
        let prefixed = |line: &dyn Fn(&str, &str) -> String| {
            let mut s: String = env.iter().map(|(k, v)| line(k, v)).collect();
            s.push_str(&self.command);
            s
        };
        let pwsh = || prefixed(&|k, v| format!("$env:{k} = {}\n", pwsh_quote(v)));
        let posix = || prefixed(&|k, v| format!("export {k}={}\n", sh_quote(v)));
        let ps_args = |script: &str| {
            json!([
                "-NoLogo",
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                script
            ])
        };
        let (shape, mut args, preview) = match shell {
            StepShell::Direct => (
                InvocationShape::Command,
                json!({ "command": self.command }),
                self.command.clone(),
            ),
            // shell.run's script host on Windows is pwsh (Windows PowerShell when pwsh is missing).
            StepShell::Pwsh if host == HostOs::Windows => {
                let s = pwsh();
                (InvocationShape::Command, json!({ "command": s }), s)
            }
            StepShell::Pwsh | StepShell::PowerShell => {
                let s = pwsh();
                let program = if shell == StepShell::Pwsh {
                    "pwsh"
                } else {
                    "powershell"
                };
                (
                    InvocationShape::Program,
                    json!({ "program": program, "args": ps_args(&s) }),
                    s,
                )
            }
            // shell.run's script host elsewhere is sh.
            StepShell::Sh if host != HostOs::Windows => {
                let s = posix();
                (InvocationShape::Command, json!({ "command": s }), s)
            }
            StepShell::Bash | StepShell::Sh => {
                let s = posix();
                let program = if shell == StepShell::Bash {
                    "bash"
                } else {
                    "sh"
                };
                (
                    InvocationShape::Program,
                    json!({ "program": program, "args": ["-c", s] }),
                    s,
                )
            }
            StepShell::Cmd => {
                let mut s = String::new();
                for (k, v) in &env {
                    s.push_str(&format!("set \"{k}={}\" && ", cmd_value(v)?));
                }
                s.push_str(&self.command);
                (
                    InvocationShape::Program,
                    json!({ "program": "cmd", "args": ["/d", "/s", "/c", s] }),
                    s,
                )
            }
        };
        if let Some(wd) = &self.working_directory {
            if !safe_relative(wd) {
                return Err(ProjectKitError::Invalid(format!(
                    "working directory {wd:?} must stay inside the repository"
                )));
            }
            args["cwd"] = json!(wd);
        }
        if let Some(t) = timeout_secs {
            args["timeout_secs"] = json!(t);
        }
        Ok(ShellRunCall {
            step_id: self.id.clone(),
            shape,
            args,
            preview,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_powershell_quote_character_is_doubled() {
        assert_eq!(pwsh_quote("a'b"), "'a''b'");
        assert_eq!(
            pwsh_quote("a\u{2019}b\u{2018}c\u{201A}\u{201B}"),
            "'a\u{2019}\u{2019}b\u{2018}\u{2018}c\u{201A}\u{201A}\u{201B}\u{201B}'"
        );
        assert_eq!(sh_quote("a'b"), "'a'\\''b'");
    }

    #[test]
    fn typographic_quotes_and_control_characters_are_refused() {
        // The injection from the security review: a typographic quote ends the
        // literal for PowerShell although a reader sees one quoted value.
        let attack = "abc\u{2019}; Remove-Item -Recurse ~\\Documents; \u{2018}";
        assert!(check_env_value("X", attack).is_err());
        assert!(check_env_value("X", "a\nb").is_err());
        assert!(check_env_value("X", "plain value 'with' ascii quotes").is_ok());
    }
}
