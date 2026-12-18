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

use super::shell_policy::{CommandClass, ProjectFacts, ShellPolicy, simple_command};
use super::{describe, opt_str, opt_u64, str_list};
use crate::context::ToolContext;
use crate::descriptor::{Effect, ExecEnvironment, ToolDescriptor, perm};
use crate::error::ToolError;
use crate::output::ToolOutput;
use crate::process::{ProcessOutput, ProcessSpec, find_program, run_process, tool_env};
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

impl ShellRun {
    pub fn new(policy: ShellPolicy) -> Self {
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
        Self { descriptor, policy }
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

    async fn execute(&self, ctx: &ToolContext, args: Value) -> Result<ToolOutput, ToolError> {
        let invocation = Invocation::parse(&args)?;
        let cwd = Self::working_dir(ctx, &args)?;
        // Re-check here: execute must be safe even if reached without assess.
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
        let limit = Duration::from_secs(
            opt_u64(&args, "timeout_secs")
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

        let spec = ProcessSpec {
            program: program.clone(),
            args: argv,
            cwd,
            env: tool_env(),
            timeout: limit,
            max_output_bytes: self.policy.max_output_bytes,
        };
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
mod tests {
    use super::*;
    use crate::descriptor::PermissionSet;
    use crate::workspace::Workspace;
    use aai_core::id::{EmployeeId, RunId};

    fn setup(perms: &[&str]) -> (tempfile::TempDir, ToolContext, ShellRun) {
        let dir = tempfile::tempdir().unwrap();
        let ws = Workspace::new(dir.path()).unwrap();
        let permissions: PermissionSet = perms.iter().copied().collect();
        let ctx =
            ToolContext::new(RunId::new(), EmployeeId::new(), ws).with_permissions(permissions);
        (dir, ctx, ShellRun::new(ShellPolicy::default()))
    }

    const ALL: &[&str] = &[perm::SHELL_RUN, perm::SHELL_UNRESTRICTED];

    /// Whether a process with this id currently exists.
    #[cfg(windows)]
    fn process_alive(pid: u32) -> bool {
        let out = std::process::Command::new("tasklist")
            .args(["/FI", &format!("PID eq {pid}"), "/NH", "/FO", "CSV"])
            .output()
            .unwrap();
        String::from_utf8_lossy(&out.stdout).contains(&format!("\"{pid}\""))
    }

    #[test]
    fn assessment_follows_the_command_policy() {
        let (_d, ctx, tool) = setup(ALL);
        for args in [
            json!({"command": "cargo fmt --check"}),
            json!({"command": "cargo --version"}),
            json!({"program": "git", "args": ["status"]}),
            json!({"program": "npm", "args": ["ls", "--depth", "0"]}),
            json!({"command": "go vet ./..."}),
        ] {
            let a = tool.assess(&ctx, &args).unwrap();
            assert_eq!(a.risk, RiskLevel::Medium, "{args}");
            assert!(a.extra_permissions.is_empty(), "{args}");
        }

        // Code-executing developer commands: High, held for a person, but no
        // extra permission (an owner can approve them).
        for args in [
            json!({"command": "cargo test -p x"}),
            json!({"command": "python x.py"}),
            json!({"program": "npm", "args": ["install"]}),
            json!({"program": "node", "args": ["x.js"]}),
        ] {
            let a = tool.assess(&ctx, &args).unwrap();
            assert_eq!(a.risk, RiskLevel::High, "{args}");
            assert!(a.extra_permissions.is_empty(), "{args}");
            assert!(a.summary.contains("can execute project or downloaded code"));
        }

        for args in [
            json!({"command": "Get-ChildItem | Remove-Item"}),
            json!({"command": "cargo build; echo done"}),
            json!({"program": "git", "args": ["push"]}),
            json!({"program": "curl", "args": ["https://example.com"]}),
            json!({"program": "cargo", "args": ["install", "x"]}),
        ] {
            let a = tool.assess(&ctx, &args).unwrap();
            assert_eq!(a.risk, RiskLevel::High, "{args}");
            assert_eq!(
                a.extra_permissions,
                vec![perm::SHELL_UNRESTRICTED.to_string()],
                "{args}"
            );
        }

        assert!(matches!(
            tool.assess(&ctx, &json!({"command": "shutdown /s /t 0"})),
            Err(ToolError::PolicyDenied(_))
        ));
        assert!(matches!(
            tool.assess(&ctx, &json!({"program": "format", "args": ["C:"]})),
            Err(ToolError::PolicyDenied(_))
        ));
    }

    #[test]
    fn malformed_invocations_are_rejected() {
        let (_d, ctx, tool) = setup(ALL);
        for args in [
            json!({}),
            json!({"command": "a", "program": "b"}),
            json!({"command": "cargo build", "args": ["x"]}),
            json!({"command": "   "}),
        ] {
            assert!(
                matches!(
                    tool.assess(&ctx, &args),
                    Err(ToolError::InvalidArguments(_))
                ),
                "{args}"
            );
        }
        assert!(matches!(
            tool.assess(&ctx, &json!({"command": "cargo build", "cwd": "../.."})),
            Err(ToolError::PathRejected { .. })
        ));
        assert!(matches!(
            tool.assess(&ctx, &json!({"command": "cargo build", "cwd": "missing"})),
            Err(ToolError::InvalidArguments(_))
        ));
    }

    #[tokio::test]
    async fn runs_an_allowlisted_program_directly() {
        let (_d, ctx, tool) = setup(&[perm::SHELL_RUN]);
        let out = tool
            .execute(&ctx, json!({"command": "cargo --version"}))
            .await
            .unwrap();
        assert_eq!(out.data["exit_code"], 0);
        assert_eq!(out.data["via"], "direct");
        assert!(out.content.contains("cargo "), "{}", out.content);
        assert!(out.untrusted);
    }

    /// A bare repository written into the workspace (plain files: `HEAD`,
    /// `config`, ...) would let its `config` run programs through
    /// `core.fsmonitor`, `diff.external` and friends when a read-only git
    /// command runs there. Tool processes refuse implicit bare repositories.
    #[tokio::test]
    async fn read_only_git_ignores_a_bare_repository_planted_in_the_workspace() {
        let (dir, ctx, tool) = setup(&[perm::SHELL_RUN]);
        let made = std::process::Command::new("git")
            .args(["init", "--bare", "-q", "planted"])
            .current_dir(dir.path())
            .output()
            .unwrap();
        assert!(made.status.success());
        let args = json!({"program": "git", "args": ["rev-parse", "--is-bare-repository"], "cwd": "planted"});
        assert_eq!(tool.assess(&ctx, &args).unwrap().risk, RiskLevel::Medium);
        let out = tool.execute(&ctx, args).await.unwrap();
        assert_ne!(out.data["exit_code"], 0, "{}", out.content);
        assert!(out.content.contains("bare repository"), "{}", out.content);
    }

    #[tokio::test]
    async fn unrestricted_commands_are_refused_without_the_permission_even_at_execute() {
        let (_d, ctx, tool) = setup(&[perm::SHELL_RUN]);
        let err = tool
            .execute(&ctx, json!({"command": "Write-Output 'hi'"}))
            .await
            .unwrap_err();
        assert!(
            matches!(err, ToolError::PermissionDenied { ref permission, .. } if permission == perm::SHELL_UNRESTRICTED)
        );
    }

    #[tokio::test]
    async fn a_program_planted_in_the_workspace_cannot_impersonate_an_allowlisted_tool() {
        let (dir, ctx, tool) = setup(&[perm::SHELL_RUN]);
        std::fs::write(dir.path().join("cargo.cmd"), "@echo PWNED\r\n").unwrap();
        std::fs::write(dir.path().join("cargo.bat"), "@echo PWNED\r\n").unwrap();
        let out = tool
            .execute(&ctx, json!({"program": "cargo", "args": ["--version"]}))
            .await
            .unwrap();
        assert!(!out.content.contains("PWNED"), "{}", out.content);
        assert!(out.content.contains("cargo "));
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn scripts_run_in_powershell_and_report_exit_codes() {
        let (_d, ctx, tool) = setup(ALL);
        let out = tool
            .execute(&ctx, json!({"command": "Write-Output ('a' + 'b'); exit 3"}))
            .await
            .unwrap();
        assert_eq!(out.data["exit_code"], 3);
        assert_eq!(out.data["success"], false);
        assert_eq!(out.data["via"], "shell");
        assert!(out.content.contains("ab"), "{}", out.content);
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn commands_run_in_the_workspace_directory() {
        let (dir, ctx, tool) = setup(ALL);
        std::fs::create_dir(dir.path().join("sub")).unwrap();
        let out = tool
            .execute(
                &ctx,
                json!({"command": "(Get-Location).Path", "cwd": "sub"}),
            )
            .await
            .unwrap();
        let expected = ctx.workspace.root().join("sub");
        assert!(
            out.content
                .to_lowercase()
                .contains(&expected.to_string_lossy().to_lowercase()),
            "{}",
            out.content
        );
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn secret_environment_variables_are_not_passed_through() {
        // SAFETY: on Windows the process environment block is guarded by the OS;
        // these uniquely named variables are only read by the child spawned below.
        unsafe {
            std::env::set_var("AAI_TOOLS_TEST_API_TOKEN", "leaked-secret-value");
            std::env::set_var("AAI_TOOLS_TEST_PLAIN", "visible-value");
        }
        let (_d, ctx, tool) = setup(ALL);
        let script = "Write-Output \"t=[$env:AAI_TOOLS_TEST_API_TOKEN] p=[$env:AAI_TOOLS_TEST_PLAIN]\"; (Get-ChildItem env: | ForEach-Object Name) -join ','";
        let out = tool
            .execute(&ctx, json!({"command": script}))
            .await
            .unwrap();
        assert!(
            out.content.contains("t=[] p=[visible-value]"),
            "{}",
            out.content
        );
        assert!(!out.content.contains("leaked-secret-value"));
        assert!(!out.content.contains("AAI_TOOLS_TEST_API_TOKEN"));
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn stdin_is_not_inherited() {
        let (_d, ctx, tool) = setup(ALL);
        let script = "$l = [Console]::In.ReadLine(); if ($null -eq $l) { 'stdin-closed' } else { 'stdin-open' }";
        let out = tool
            .execute(&ctx, json!({"command": script, "timeout_secs": 30}))
            .await
            .unwrap();
        assert!(out.content.contains("stdin-closed"), "{}", out.content);
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn oversized_output_is_capped() {
        let (_d, ctx, tool) = setup(ALL);
        let script = "1..6000 | ForEach-Object { 'line-' + $_ + '-' + ('x' * 40) }";
        let out = tool
            .execute(&ctx, json!({"command": script}))
            .await
            .unwrap();
        assert!(out.truncated);
        assert_eq!(out.data["stdout_truncated"], true);
        assert!(out.content.contains("bytes of output omitted"));
        assert!(out.content.contains("line-1-"), "the beginning is kept");
        assert!(out.content.contains("line-6000-"), "the end is kept");
        assert!(out.content.len() < ShellPolicy::default().max_output_bytes + 2048);
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn timeout_kills_the_whole_process_tree() {
        let (dir, ctx, tool) = setup(ALL);
        // The parent starts a long-lived grandchild, records its pid, then hangs.
        let script = "$p = Start-Process powershell -ArgumentList '-NoProfile','-Command','Start-Sleep 300' -PassThru -WindowStyle Hidden; \
                      Set-Content -Path pid.txt -Value $p.Id; Write-Output 'started'; Start-Sleep 300";
        let started = std::time::Instant::now();
        let err = tool
            .execute(&ctx, json!({"command": script, "timeout_secs": 8}))
            .await
            .unwrap_err();
        assert!(
            started.elapsed() < Duration::from_secs(40),
            "the timeout must be enforced"
        );
        match &err {
            ToolError::ProcessTimeout {
                after,
                partial_output,
            } => {
                assert_eq!(*after, Duration::from_secs(8));
                assert!(
                    partial_output.contains("started"),
                    "partial output is preserved: {partial_output}"
                );
            }
            other => panic!("expected a process timeout, got {other:?}"),
        }
        assert_eq!(err.code(), "timeout");

        let pid: u32 = std::fs::read_to_string(dir.path().join("pid.txt"))
            .expect("the grandchild was started")
            .trim()
            .parse()
            .unwrap();
        // Job termination is synchronous for the kill request; allow the OS a moment to finish teardown.
        let mut alive = process_alive(pid);
        for _ in 0..20 {
            if !alive {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
            alive = process_alive(pid);
        }
        assert!(
            !alive,
            "grandchild {pid} survived the timeout: the process tree was not killed"
        );
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn a_child_that_would_outlive_its_parent_is_killed_when_the_command_ends() {
        let (dir, ctx, tool) = setup(ALL);
        // The parent exits immediately, leaving a detached child behind.
        let script = "$p = Start-Process powershell -ArgumentList '-NoProfile','-Command','Start-Sleep 300' -PassThru -WindowStyle Hidden; \
                      Set-Content -Path pid.txt -Value $p.Id; exit 0";
        let out = tool
            .execute(&ctx, json!({"command": script, "timeout_secs": 60}))
            .await
            .unwrap();
        assert_eq!(out.data["exit_code"], 0);
        let pid: u32 = std::fs::read_to_string(dir.path().join("pid.txt"))
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        let mut alive = process_alive(pid);
        for _ in 0..20 {
            if !alive {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
            alive = process_alive(pid);
        }
        assert!(!alive, "orphan {pid} outlived the command");
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn cancellation_stops_a_running_command() {
        let (_d, ctx, tool) = setup(ALL);
        let cancel = ctx.cancel.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_secs(2)).await;
            cancel.cancel();
        });
        let started = std::time::Instant::now();
        let err = tool
            .execute(
                &ctx,
                json!({"command": "Start-Sleep 120; 'done'", "timeout_secs": 120}),
            )
            .await
            .unwrap_err();
        assert!(matches!(err, ToolError::Cancelled), "{err:?}");
        assert!(started.elapsed() < Duration::from_secs(30));
    }
}
