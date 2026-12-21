//! `shell.run`: run a command in the workspace directory.
//!
//! id `shell.run`, permission `shell.run`, effect External. Risk is Medium
//! only for routine commands that execute no project or downloaded code
//! (version queries, read-only git, formatting, dependency listings); High
//! for developer tools used to build, test, run or install (held for a
//! person under the default approval policy); High plus the
//! `shell.unrestricted` permission for anything else. See [`ShellPolicy`].
//! Every process gets no stdin, an environment scrubbed of secret-looking
//! variables, capped output capture, a hard timeout that kills its whole
//! process tree, and the Job Object restrictions described in
//! [`crate::process`].

use super::shell_policy::{CommandClass, ProjectFacts, ShellPolicy, destructive, simple_command};
use super::{describe, opt_str, opt_u64, str_list};
use crate::context::ToolContext;
use crate::descriptor::{Effect, ExecEnvironment, ToolDescriptor, perm};
use crate::destructive::{Destructive, expand_glob};
use crate::error::ToolError;
use crate::outgoing::Outgoing;
use crate::output::ToolOutput;
use crate::process::{
    ProcessOutput, ProcessSpec, employee_home, find_program, run_process, tool_env,
    with_employee_home,
};
use crate::tool::{CallAssessment, Tool};
use crate::workspace::Access;
use aai_core::RiskLevel;
use async_trait::async_trait;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::time::Duration;

pub struct ShellRun {
    descriptor: ToolDescriptor,
    policy: ShellPolicy,
    /// The owner's extra "always ask" patterns, shared with the settings.
    extras: destructive::GuardExtras,
}

/// The two accepted argument shapes.
enum Invocation {
    /// A script for PowerShell (`command`).
    Script(String),
    /// A program and its arguments, run without any shell (`program` + `args`).
    Direct { program: String, args: Vec<String> },
}

impl Invocation {
    fn parse(args: &Value) -> Result<Self, ToolError> {
        let command = opt_str(args, "command")
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let program = opt_str(args, "program")
            .map(str::trim)
            .filter(|s| !s.is_empty());
        match (command, program) {
            (Some(script), None) => {
                if args.get("args").is_some() {
                    return Err(ToolError::InvalidArguments(
                        "\"args\" is only valid together with \"program\"".into(),
                    ));
                }
                Ok(Self::Script(script.to_string()))
            }
            (None, Some(program)) => Ok(Self::Direct {
                program: program.to_string(),
                args: str_list(args, "args"),
            }),
            (Some(_), Some(_)) => Err(ToolError::InvalidArguments(
                "give either \"command\" or \"program\", not both".into(),
            )),
            (None, None) => Err(ToolError::InvalidArguments(
                "give \"command\" (a shell command line) or \"program\" (+ \"args\")".into(),
            )),
        }
    }

    fn preview(&self) -> String {
        let text = match self {
            Self::Script(script) => script.clone(),
            Self::Direct { program, args } => std::iter::once(program.as_str())
                .chain(args.iter().map(String::as_str))
                .collect::<Vec<_>>()
                .join(" "),
        };
        let mut shown: String = text.chars().filter(|c| !c.is_control()).take(300).collect();
        if text.chars().count() > 300 {
            shown.push_str("...");
        }
        shown
    }
}

/// A command the policy let through, ready to start.
#[derive(Debug, Clone)]
pub struct PreparedCommand {
    pub spec: ProcessSpec,
    pub class: CommandClass,
    /// `direct`, or `shell` when a script host runs it.
    via: &'static str,
}

impl ShellRun {
    pub fn new(policy: ShellPolicy) -> Self {
        Self::with_guard(policy, destructive::GuardExtras::default())
    }

    /// [`ShellRun::new`] that also asks about the owner's extra patterns.
    pub fn with_guard(policy: ShellPolicy, extras: destructive::GuardExtras) -> Self {
        let mut descriptor = describe(
            "shell.run",
            "Run command",
            "Run a command in the project workspace directory. Either give `command` (a command line; simple ones such as \
             `cargo test -p mycrate` run directly, anything with quotes, pipes or chaining runs in PowerShell) or `program` plus `args` \
             (no shell involved). Version queries, read-only git, cargo fmt/tree/metadata, rustfmt, npm ls/view/outdated and \
             go build/vet/fmt/list are routine. Anything that builds, tests, runs or installs project or downloaded code \
             (cargo build/test/run, npm install/run/test, python or node on a file, dotnet build, go test/run) is high risk and \
             waits for a person's approval; other programs, scripts, installs and publishes also need extra permission. \
             There is no stdin, and secret-looking environment variables are removed.",
            json!({
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "command": {"type": "string", "minLength": 1, "maxLength": 20000, "description": "Command line or PowerShell script."},
                    "program": {"type": "string", "minLength": 1, "maxLength": 1000, "description": "Program to run directly, e.g. cargo."},
                    "args": {"type": "array", "items": {"type": "string", "maxLength": 20000}, "maxItems": 200, "description": "Arguments for program."},
                    "cwd": {"type": "string", "minLength": 1, "description": "Workspace-relative working directory (default: workspace root)."},
                    "timeout_secs": {"type": "integer", "minimum": 1, "maximum": policy.max_timeout_secs, "description": "Kill the command after this many seconds."}
                }
            }),
            "Exit code, stdout and stderr (long output keeps its beginning and end).",
            perm::SHELL_RUN,
            ExecEnvironment::Process,
            // The process timeout fires first and reports properly; this is the backstop.
            Duration::from_secs(policy.max_timeout_secs + 30),
            RiskLevel::Medium,
            Effect::External,
        );
        descriptor.limits.max_output_bytes = policy.max_output_bytes * 2 + 4096;
        Self {
            descriptor,
            policy,
            extras,
        }
    }

    /// Classify the call as it would run in `cwd` (project files there and
    /// in its ancestors up to the workspace root can redirect tools).
    fn classify(&self, ctx: &ToolContext, invocation: &Invocation, cwd: &Path) -> CommandClass {
        let project = ProjectFacts::scan(ctx.workspace.root(), cwd);
        match invocation {
            Invocation::Script(script) => self.policy.classify_script(script, &project),
            Invocation::Direct { program, args } => {
                self.policy.classify_direct(program, args, &project)
            }
        }
    }

    /// Classify the call and work out the exact process to start, without
    /// starting it. Refuses what the policy or the permissions refuse.
    pub fn prepare(&self, ctx: &ToolContext, args: &Value) -> Result<PreparedCommand, ToolError> {
        let invocation = Invocation::parse(args)?;
        let cwd = Self::working_dir(ctx, args)?;
        let class = self.classify(ctx, &invocation, &cwd);
        match &class {
            CommandClass::Denied { reason } => return Err(ToolError::PolicyDenied(reason.clone())),
            CommandClass::Unrestricted { .. } if !ctx.has_permission(perm::SHELL_UNRESTRICTED) => {
                return Err(ToolError::PermissionDenied {
                    tool: self.descriptor.id.clone(),
                    permission: perm::SHELL_UNRESTRICTED.to_string(),
                });
            }
            _ => {}
        }
        let timeout = Duration::from_secs(
            opt_u64(args, "timeout_secs")
                .unwrap_or(self.policy.default_timeout_secs)
                .clamp(1, self.policy.max_timeout_secs),
        );
        let (program, argv, via) = match invocation {
            Invocation::Direct { program, args } => {
                (resolve_program(ctx, &program)?, args, "direct")
            }
            Invocation::Script(script) => match simple_command(&script) {
                // A simple command line is executed exactly as it was classified, with no shell in between.
                Some((program, args)) => (resolve_program(ctx, &program)?, args, "direct"),
                None => {
                    let (host, mut host_args) = script_host()?;
                    let is_powershell = host
                        .file_stem()
                        .is_some_and(|s| !s.eq_ignore_ascii_case("sh"));
                    host_args.push(if is_powershell {
                        // Make PowerShell emit UTF-8 so captured output decodes correctly.
                        format!("[Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false); {script}")
                    } else {
                        script
                    });
                    (host, host_args, "shell")
                }
            },
        };
        // Not the owner's "~" (ssh keys, git config, tool logins).
        let home = employee_home(&ctx.employee_id.to_string())
            .map_err(|e| ToolError::Io(format!("the employee's home folder: {e}")))?;
        Ok(PreparedCommand {
            spec: ProcessSpec {
                program,
                args: argv,
                cwd,
                env: with_employee_home(tool_env(), &home),
                timeout,
                max_output_bytes: self.policy.max_output_bytes,
            },
            class,
            via,
        })
    }

    fn working_dir(ctx: &ToolContext, args: &Value) -> Result<PathBuf, ToolError> {
        let cwd = ctx.workspace.resolve_checked(
            opt_str(args, "cwd").unwrap_or("."),
            Access::Read,
            &ctx.permissions,
        )?;
        if !cwd.abs().is_dir() {
            return Err(ToolError::InvalidArguments(format!(
                "cwd {} is not a directory",
                cwd.display()
            )));
        }
        Ok(cwd.abs().to_path_buf())
    }
}

/// Resolve the program of a direct invocation to a file to execute.
fn resolve_program(ctx: &ToolContext, program: &str) -> Result<PathBuf, ToolError> {
    let is_path = program.contains(['/', '\\', ':']);
    if !is_path {
        return find_program(program).ok_or_else(|| {
            ToolError::Execution(format!("program {program:?} was not found on PATH"))
        });
    }
    let path = PathBuf::from(program);
    if path.is_absolute() {
        return Ok(path);
    }
    // A relative program path means a file in the workspace; it may not escape it.
    Ok(ctx.workspace.resolve(program)?.abs().to_path_buf())
}

/// PowerShell 7 if installed, otherwise Windows PowerShell; `sh` elsewhere.
fn script_host() -> Result<(PathBuf, Vec<String>), ToolError> {
    let powershell_args = || {
        vec![
            "-NoLogo".to_string(),
            "-NoProfile".to_string(),
            "-NonInteractive".to_string(),
            "-Command".to_string(),
        ]
    };
    if let Some(pwsh) = find_program("pwsh") {
        return Ok((pwsh, powershell_args()));
    }
    if cfg!(windows) {
        if let Some(ps) = find_program("powershell") {
            return Ok((ps, powershell_args()));
        }
        if let Some(root) = std::env::var_os("SystemRoot") {
            let ps = PathBuf::from(root)
                .join("System32")
                .join("WindowsPowerShell")
                .join("v1.0")
                .join("powershell.exe");
            if ps.is_file() {
                return Ok((ps, powershell_args()));
            }
        }
        return Err(ToolError::Execution(
            "neither pwsh nor powershell.exe could be found".into(),
        ));
    }
    find_program("sh")
        .map(|sh| (sh, vec!["-c".to_string()]))
        .ok_or_else(|| ToolError::Execution("no shell (pwsh or sh) found on PATH".into()))
}

/// The approval card text and the files to snapshot for destructive findings.
fn destructive_plan(
    root: &Path,
    cwd: &Path,
    findings: &[destructive::DestructiveFinding],
) -> Destructive {
    use destructive::DestructiveKind::*;
    let mut d = Destructive {
        summary: findings.iter().map(|f| f.summary()).collect(),
        ..Destructive::default()
    };
    for f in findings {
        if f.whole_tree {
            d.capture(root, cwd, ".");
            continue;
        }
        match f.kind {
            ForcePush => d
                .snapshot_gaps
                .push("a push changes the remote, not files here".into()),
            Format => d
                .snapshot_gaps
                .push("a disk format cannot be snapshotted".into()),
            Uninstall => d
                .snapshot_gaps
                .push("an uninstalled program cannot be snapshotted".into()),
            Unreadable => d
                .snapshot_gaps
                .push("which files it touches cannot be read from the command".into()),
            _ if f.targets.is_empty() => d
                .snapshot_gaps
                .push(format!("`{}` names no files to snapshot", f.command)),
            _ => {
                for t in &f.targets {
                    if t.contains(['$', '%']) {
                        d.snapshot_gaps
                            .push(format!("`{t}` is only known when it runs"));
                    } else if t.contains(['*', '?']) {
                        for p in expand_glob(cwd, t) {
                            d.capture(root, &p, t);
                        }
                    } else {
                        let p = Path::new(t);
                        let p = if p.is_absolute() {
                            p.to_path_buf()
                        } else {
                            cwd.join(p)
                        };
                        d.capture(root, &lexical(&p), t);
                    }
                }
            }
        }
    }
    d
}

/// `a/b/../c` -> `a/c` without touching the file system, so `..` cannot
/// make a path outside the workspace look inside it.
fn lexical(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in path.components() {
        match c {
            std::path::Component::ParentDir => {
                out.pop();
            }
            std::path::Component::CurDir => {}
            other => out.push(other),
        }
    }
    out
}

/// Shared rendering of a finished process for the model.
pub(crate) fn render_process_output(out: &ProcessOutput) -> String {
    let mut text = match out.exit_code {
        Some(code) => format!("exit code: {code}\n"),
        None => "exit code: none (process was killed)\n".to_string(),
    };
    if !out.stdout.trim().is_empty() {
        text.push_str("--- stdout ---\n");
        text.push_str(out.stdout.trim_end());
        text.push('\n');
    }
    if !out.stderr.trim().is_empty() {
        text.push_str("--- stderr ---\n");
        text.push_str(out.stderr.trim_end());
        text.push('\n');
    }
    text
}

/// Convert a timed-out process into the error the gatekeeper audits as a timeout.
pub(crate) fn timeout_error(out: &ProcessOutput, limit: Duration) -> ToolError {
    let combined = render_process_output(out);
    let chars: Vec<char> = combined.chars().collect();
    let tail: String = chars[chars.len().saturating_sub(4000)..].iter().collect();
    ToolError::ProcessTimeout {
        after: limit,
        partial_output: tail,
    }
}

#[async_trait]
impl Tool for ShellRun {
    fn descriptor(&self) -> &ToolDescriptor {
        &self.descriptor
    }

    fn assess(&self, ctx: &ToolContext, args: &Value) -> Result<CallAssessment, ToolError> {
        let invocation = Invocation::parse(args)?;
        let cwd = Self::working_dir(ctx, args)?;
        match self.classify(ctx, &invocation, &cwd) {
            CommandClass::Denied { reason } => Err(ToolError::PolicyDenied(reason)),
            CommandClass::Allowlisted => Ok(CallAssessment {
                risk: RiskLevel::Medium,
                extra_permissions: Vec::new(),
                summary: format!("run: {}", invocation.preview()),
            }),
            CommandClass::NeedsApproval { reason } => Ok(CallAssessment {
                risk: RiskLevel::High,
                extra_permissions: Vec::new(),
                summary: format!(
                    "run command that can execute project or downloaded code as the user ({reason}): {}",
                    invocation.preview()
                ),
            }),
            CommandClass::Unrestricted { reason } => Ok(CallAssessment {
                risk: RiskLevel::High,
                extra_permissions: vec![perm::SHELL_UNRESTRICTED.to_string()],
                summary: format!(
                    "run unrestricted command ({reason}): {}",
                    invocation.preview()
                ),
            }),
        }
    }

    fn destructive(&self, ctx: &ToolContext, args: &Value) -> Option<Destructive> {
        let invocation = Invocation::parse(args).ok()?;
        // A cwd that does not resolve is refused by `assess` before this runs.
        let cwd = Self::working_dir(ctx, args).ok()?;
        // Always read, also for commands that do not name git in plain
        // text (an encoded command can still run a git alias).
        let cx = destructive::Context {
            extra: self.extras.get(),
            git_aliases: destructive::gitconfig::repo_aliases(&cwd, ctx.workspace.root()),
        };
        let findings = match &invocation {
            Invocation::Script(script) => destructive::in_script_with(script, &cx),
            Invocation::Direct { program, args } => destructive::in_direct_with(program, args, &cx),
        };
        if findings.is_empty() {
            return None;
        }
        Some(destructive_plan(ctx.workspace.root(), &cwd, &findings))
    }

    /// A program can connect to anywhere; only its command line is known.
    async fn outgoing(&self, _: &ToolContext, _: &Value) -> Result<Outgoing, ToolError> {
        Ok(Outgoing::default())
    }

    async fn execute(&self, ctx: &ToolContext, args: Value) -> Result<ToolOutput, ToolError> {
        // Classified here again: execute must be safe even if reached without assess.
        let PreparedCommand { spec, class, via } = self.prepare(ctx, &args)?;
        let limit = spec.timeout;
        let program = spec.program.clone();
        let out = run_process(spec, &ctx.cancel).await?;
        if out.timed_out {
            return Err(timeout_error(&out, limit));
        }
        let truncated = out.stdout_truncated || out.stderr_truncated;
        Ok(ToolOutput::text(render_process_output(&out))
            .with_data(json!({
                "exit_code": out.exit_code,
                "success": out.exit_code == Some(0),
                "duration_ms": u64::try_from(out.duration.as_millis()).unwrap_or(u64::MAX),
                "program": program.to_string_lossy(),
                "via": via,
                "unrestricted": matches!(class, CommandClass::Unrestricted { .. }),
                "routine": matches!(class, CommandClass::Allowlisted),
                "stdout_truncated": out.stdout_truncated,
                "stderr_truncated": out.stderr_truncated,
            }))
            .untrusted()
            .truncated(truncated))
    }
}

#[cfg(test)]
mod tests;
