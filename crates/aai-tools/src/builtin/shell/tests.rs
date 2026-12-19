use super::*;
use crate::descriptor::PermissionSet;
use crate::workspace::Workspace;
use aai_core::id::{EmployeeId, RunId};

fn setup(perms: &[&str]) -> (tempfile::TempDir, ToolContext, ShellRun) {
    let dir = tempfile::tempdir().unwrap();
    let ws = Workspace::new(dir.path()).unwrap();
    let permissions: PermissionSet = perms.iter().copied().collect();
    let ctx = ToolContext::new(RunId::new(), EmployeeId::new(), ws).with_permissions(permissions);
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
    let args =
        json!({"program": "git", "args": ["rev-parse", "--is-bare-repository"], "cwd": "planted"});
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
    let script =
        "$l = [Console]::In.ReadLine(); if ($null -eq $l) { 'stdin-closed' } else { 'stdin-open' }";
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
