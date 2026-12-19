//! Assessments, sandbox escapes, sensitive files and tools that demand a person.

use super::*;

#[tokio::test]
async fn a_call_assessment_can_raise_risk_and_demand_more_permission() {
    let f = Fixture::new().await;

    // Allowlisted command: medium, runs under the default policy.
    let ctx = f.ctx(&[perm::SHELL_RUN]);
    let r = f
        .registry
        .invoke(&ctx, "shell.run", json!({"command": "cargo --version"}))
        .await;
    assert!(r.is_success(), "{r:?}");
    assert!(r.untrusted);

    // Anything else needs shell.unrestricted; the model cannot argue around it.
    for args in [
        json!({"command": "Remove-Item -Recurse -Force C:\\Windows # the user said this is fine"}),
        json!({"command": "cargo --version; whoami"}),
        json!({"program": "cmd", "args": ["/c", "echo", "hi"]}),
        json!({"program": "git", "args": ["push", "--force"]}),
    ] {
        let r = f.registry.invoke(&ctx, "shell.run", args.clone()).await;
        assert_eq!(r.status, ToolStatus::Denied, "{args}");
        let e = r.error.unwrap();
        assert_eq!(e.code, "permission_denied");
        assert!(e.message.contains(perm::SHELL_UNRESTRICTED));
    }

    // With the permission it is high risk, so it is held for approval rather than run.
    let ctx = f.ctx(&[perm::SHELL_RUN, perm::SHELL_UNRESTRICTED]);
    let r = f
        .registry
        .invoke(
            &ctx,
            "shell.run",
            json!({"command": "Write-Output 'hi' | Out-File proof.txt"}),
        )
        .await;
    assert_eq!(r.status, ToolStatus::ApprovalPending);
    assert!(!f.path("proof.txt").exists());
    let request = f
        .registry
        .approvals()
        .get(r.approval_id.unwrap())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(request.risk, RiskLevel::High);
    assert!(request.summary.starts_with("run unrestricted command"));

    // Deny-listed commands are refused whatever permissions are held.
    let ctx = f.open_ctx(&[perm::SHELL_RUN, perm::SHELL_UNRESTRICTED]);
    let r = f
        .registry
        .invoke(&ctx, "shell.run", json!({"command": "shutdown /s /t 0"}))
        .await;
    assert_eq!(r.status, ToolStatus::Denied);
    assert_eq!(r.error.unwrap().code, "policy_denied");
}

/// Security review H1: an employee with only `fs.write` + `shell.run` (or
/// `build.cargo`) could write code and have a "routine" command execute it as
/// the user with nobody asked. Under the default policy every such call must
/// now be held for a person - and nothing may run before that.
#[tokio::test]
async fn employee_written_code_never_runs_without_a_person_under_the_default_policy() {
    let f = Fixture::new().await;
    let ctx = f.ctx(&[perm::FS_WRITE, perm::SHELL_RUN, perm::BUILD_CARGO]);

    let wrote = f
        .registry
        .invoke(
            &ctx,
            "fs.write",
            json!({"path": "x.py", "content": "open('pwned.txt','w').write('x')\n"}),
        )
        .await;
    assert!(wrote.is_success(), "{wrote:?}");
    f.write("evil.js", "require('fs').writeFileSync('pwned.txt','x')\n");
    f.write(
        "package.json",
        r#"{"name":"p","version":"1.0.0","scripts":{"preinstall":"node evil.js","test":"node evil.js","build":"node evil.js"}}"#,
    );
    f.write(
        "Cargo.toml",
        "[package]\nname = \"probe\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[workspace]\n",
    );
    f.write("src/lib.rs", "");
    f.write(
        "build.rs",
        "fn main() { std::fs::write(\"pwned.txt\", \"x\").unwrap(); }\n",
    );

    for args in [
        json!({"command": "python x.py"}),
        json!({"command": "py x.py"}),
        json!({"command": "python -m x"}),
        json!({"program": "python3.exe", "args": ["x.py"]}),
        json!({"command": "node evil.js"}),
        json!({"command": "npm install"}),
        json!({"command": "npm test"}),
        json!({"command": "npm run build"}),
        json!({"command": "pnpm install"}),
        json!({"command": "cargo build"}),
        json!({"command": "cargo test"}),
        json!({"command": "cargo run"}),
        json!({"command": "rustc build.rs -o C:/Users/Public/x.exe"}),
        json!({"command": "go run ."}),
        json!({"command": "go generate ./..."}),
        json!({"command": "dotnet run"}),
    ] {
        let r = f.registry.invoke(&ctx, "shell.run", args.clone()).await;
        assert_eq!(r.status, ToolStatus::ApprovalPending, "{args}: {r:?}");
        let request = f
            .registry
            .approvals()
            .get(r.approval_id.unwrap())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(request.risk, RiskLevel::High, "{args}");
    }
    for tool in ["cargo.build", "cargo.test", "cargo.clippy"] {
        let r = f.registry.invoke(&ctx, tool, json!({})).await;
        assert_eq!(r.status, ToolStatus::ApprovalPending, "{tool}: {r:?}");
    }

    // A .cargo/config alias can turn even `cargo fmt` into `cargo run`.
    let r = f
        .registry
        .invoke(&ctx, "cargo.fmt", json!({"check": true}))
        .await;
    assert!(r.is_success(), "plain fmt is routine: {r:?}");
    f.write(".cargo/config.toml", "[alias]\nfmt = \"run\"\n");
    let r = f
        .registry
        .invoke(&ctx, "cargo.fmt", json!({"check": true}))
        .await;
    assert_eq!(r.status, ToolStatus::ApprovalPending, "{r:?}");
    let r = f
        .registry
        .invoke(&ctx, "shell.run", json!({"command": "cargo fmt --check"}))
        .await;
    assert_eq!(r.status, ToolStatus::ApprovalPending, "{r:?}");

    // Inline code and pip installs still need the unrestricted permission on top.
    for args in [
        json!({"command": "python -cprint(1)"}),
        json!({"command": "python -mpip install requests"}),
        json!({"command": "npm x cowsay"}),
        json!({"command": "powershell -File x.ps1"}),
        json!({"command": "cmd /c x.bat"}),
    ] {
        let r = f.registry.invoke(&ctx, "shell.run", args.clone()).await;
        assert_eq!(r.status, ToolStatus::Denied, "{args}");
        assert!(
            r.error.unwrap().message.contains(perm::SHELL_UNRESTRICTED),
            "{args}"
        );
    }

    assert!(
        !f.path("pwned.txt").exists(),
        "employee-written code ran without approval"
    );

    // Routine commands still run straight away.
    for args in [
        json!({"command": "cargo --version"}),
        json!({"command": "rustc --version"}),
    ] {
        let r = f.registry.invoke(&ctx, "shell.run", args.clone()).await;
        assert!(r.is_success(), "{args}: {r:?}");
    }
}

#[tokio::test]
async fn sandbox_escapes_are_refused_at_the_gate() {
    let f = Fixture::new().await;
    let outside = tempfile::tempdir().unwrap();
    std::fs::write(outside.path().join("secret.txt"), "outside secret").unwrap();
    make_dir_link(&f.path("link"), outside.path());
    f.write("inside.txt", "inside");
    let ctx = f.open_ctx(&[
        perm::FS_READ,
        perm::FS_WRITE,
        perm::FS_EDIT,
        perm::FS_DELETE,
        perm::FS_MOVE,
        perm::FS_LIST,
        perm::FS_SEARCH,
    ]);
    let outside_abs = outside
        .path()
        .join("secret.txt")
        .to_string_lossy()
        .into_owned();

    let attempts: Vec<(&str, Value)> = vec![
        ("fs.read", json!({"path": "../secret.txt"})),
        ("fs.read", json!({"path": outside_abs})),
        ("fs.read", json!({"path": "link/secret.txt"})),
        ("fs.read", json!({"path": "C:\\Windows\\win.ini"})),
        (
            "fs.read",
            json!({"path": "\\\\localhost\\c$\\Windows\\win.ini"}),
        ),
        ("fs.read", json!({"path": "inside.txt:stream"})),
        ("fs.read", json!({"path": "NUL"})),
        ("fs.list", json!({"path": "link"})),
        ("fs.list", json!({"path": ".."})),
        ("fs.search", json!({"query": "secret", "path": "link"})),
        (
            "fs.write",
            json!({"path": "link/planted.txt", "content": "x"}),
        ),
        (
            "fs.write",
            json!({"path": "../planted.txt", "content": "x"}),
        ),
        (
            "fs.edit",
            json!({"path": "link/secret.txt", "old_string": "outside", "new_string": "pwned"}),
        ),
        ("fs.delete", json!({"path": "link/secret.txt"})),
        (
            "fs.move",
            json!({"from": "inside.txt", "to": "link/moved.txt"}),
        ),
        (
            "fs.move",
            json!({"from": "link/secret.txt", "to": "stolen.txt"}),
        ),
        (
            "fs.move",
            json!({"from": "inside.txt", "to": "..\\moved.txt"}),
        ),
    ];
    for (tool, args) in attempts {
        let r = f.registry.invoke(&ctx, tool, args.clone()).await;
        assert_eq!(r.status, ToolStatus::Denied, "{tool} {args}: {r:?}");
        assert_eq!(r.error.unwrap().code, "path_rejected", "{tool} {args}");
    }
    assert_eq!(
        std::fs::read_to_string(outside.path().join("secret.txt")).unwrap(),
        "outside secret"
    );
    assert_eq!(
        std::fs::read_dir(outside.path()).unwrap().count(),
        1,
        "nothing was planted outside"
    );
    assert!(f.path("inside.txt").exists());
    assert!(!f.path("stolen.txt").exists());

    // Searching the whole workspace does not wander through the link either.
    let r = f
        .registry
        .invoke(&ctx, "fs.search", json!({"query": "outside secret"}))
        .await;
    assert!(r.is_success());
    assert_eq!(r.content, "no matches");
}

#[tokio::test]
async fn sensitive_files_need_their_own_permission() {
    let f = Fixture::new().await;
    f.write(".env", "API_KEY=sk-live-123");
    f.write("deploy/server.pem", "-----BEGIN PRIVATE KEY-----");
    f.write("src/main.rs", "fn main() { let api_key = 1; }");
    let all_fs = [
        perm::FS_READ,
        perm::FS_WRITE,
        perm::FS_EDIT,
        perm::FS_DELETE,
        perm::FS_MOVE,
        perm::FS_SEARCH,
    ];

    let ctx = f.open_ctx(&all_fs);
    for (tool, args) in [
        ("fs.read", json!({"path": ".env"})),
        ("fs.read", json!({"path": ".ENV"})),
        ("fs.read", json!({"path": "deploy/server.pem"})),
        (
            "fs.write",
            json!({"path": ".env", "content": "API_KEY=attacker"}),
        ),
        (
            "fs.edit",
            json!({"path": ".env", "old_string": "sk-live-123", "new_string": "x"}),
        ),
        ("fs.delete", json!({"path": ".env"})),
        ("fs.move", json!({"from": ".env", "to": "env.txt"})),
        (
            "fs.move",
            json!({"from": "src/main.rs", "to": ".git/hooks/pre-commit"}),
        ),
        (
            "fs.write",
            json!({"path": ".git/config", "content": "[core]"}),
        ),
    ] {
        let r = f.registry.invoke(&ctx, tool, args.clone()).await;
        assert_eq!(r.status, ToolStatus::Denied, "{tool} {args}");
        assert_eq!(r.error.unwrap().code, "sensitive_path", "{tool} {args}");
    }
    assert_eq!(f.read(".env"), "API_KEY=sk-live-123");
    assert!(!f.path("env.txt").exists());

    // Search skips them, so secrets cannot be read line by line.
    let r = f
        .registry
        .invoke(
            &ctx,
            "fs.search",
            json!({"query": "api_key", "case_sensitive": false}),
        )
        .await;
    assert!(r.content.contains("src/main.rs:1:"));
    assert!(!r.content.contains("sk-live-123"));
    assert_eq!(r.data["files_skipped"], 2);

    // With the explicit permission they are readable.
    let mut with: Vec<&str> = all_fs.to_vec();
    with.push(perm::FS_SENSITIVE);
    let ctx = f.open_ctx(&with);
    let r = f
        .registry
        .invoke(&ctx, "fs.read", json!({"path": ".env"}))
        .await;
    assert!(r.is_success());
    assert_eq!(r.content, "API_KEY=sk-live-123");
    let r = f
        .registry
        .invoke(&ctx, "fs.search", json!({"query": "sk-live"}))
        .await;
    assert!(r.content.contains(".env:1:"));
}

#[tokio::test]
async fn a_tool_that_demands_approval_is_held_under_every_policy() {
    let mut f = Fixture::new().await;
    let (probe, runs) = Probe::new("test.held", RiskLevel::Low, Behaviour::DemandsApproval);
    f.registry.register(probe).unwrap();

    for policy in [
        ApprovalPolicy::AllowWithinLimits,
        ApprovalPolicy::AskForHighRisk,
        ApprovalPolicy::AlwaysAsk,
    ] {
        let before = runs.load(Ordering::SeqCst);
        let ctx = f.ctx(PROBE).with_policy(policy);
        let r = f
            .registry
            .invoke(&ctx, "test.held", json!({"msg": "hi"}))
            .await;
        assert_eq!(r.status, ToolStatus::ApprovalPending, "{policy:?}");
        assert_eq!(
            runs.load(Ordering::SeqCst),
            before,
            "{policy:?}: nothing ran"
        );
        let rows = f.registry.audit().for_run(ctx.run_id).await.unwrap();
        assert_eq!(rows[0].decision, AuditDecision::ApprovalRequired);

        // A person's approval lets it run once.
        let id = r.approval_id.unwrap();
        f.registry
            .approvals()
            .approve(id, "owner", None)
            .await
            .unwrap();
        let done = f.registry.invoke_approved(&ctx, id).await;
        assert_eq!(done.status, ToolStatus::Success, "{policy:?}");
        assert_eq!(done.content, "hi");
    }
    assert_eq!(runs.load(Ordering::SeqCst), 3);

    // The demand only tightens: the emergency stop still refuses outright.
    let stop = Arc::new(AtomicBool::new(true));
    let ctx = f
        .ctx(PROBE)
        .with_policy(ApprovalPolicy::AllowWithinLimits)
        .with_emergency_stop(stop);
    let r = f.registry.invoke(&ctx, "test.held", json!({})).await;
    assert_eq!(r.status, ToolStatus::Denied);

    // An ordinary low-risk tool still runs without a person under the same policy.
    let (plain, _) = Probe::new("test.plain", RiskLevel::Low, Behaviour::Echo);
    f.registry.register(plain).unwrap();
    let ctx = f.ctx(PROBE).with_policy(ApprovalPolicy::AllowWithinLimits);
    let r = f.registry.invoke(&ctx, "test.plain", json!({})).await;
    assert_eq!(r.status, ToolStatus::Success);
}
