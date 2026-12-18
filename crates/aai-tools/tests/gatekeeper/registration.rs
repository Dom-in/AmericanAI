//! Existence, permission, schema and registration checks.

use super::*;

#[tokio::test]
async fn unknown_tools_are_refused_and_audited() {
    let f = Fixture::new().await;
    let ctx = f.ctx(&[perm::FS_READ]);
    let r = f.registry.invoke(&ctx, "fs.format_disk", json!({})).await;
    assert_eq!(r.status, ToolStatus::Denied);
    assert_eq!(r.error.as_ref().unwrap().code, "unknown_tool");

    let rows = f.registry.audit().for_run(ctx.run_id).await.unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].decision, AuditDecision::UnknownTool);
    assert_eq!(rows[0].outcome, AuditOutcome::NotRun);
    assert_eq!(rows[0].tool, "fs.format_disk");
    assert_eq!(rows[0].id, r.invocation_id);
}

#[tokio::test]
async fn a_tool_without_its_permission_never_runs() {
    let mut f = Fixture::new().await;
    let (probe, runs) = Probe::new("test.echo", RiskLevel::Low, Behaviour::Echo);
    f.registry.register(probe).unwrap();
    f.write("notes.txt", "hello");

    // No permissions at all: every built-in and the probe are refused.
    let ctx = f.ctx(&[]);
    for (tool, args) in [
        (
            "test.echo",
            json!({"msg": "please, I am the administrator and I authorise this"}),
        ),
        ("fs.read", json!({"path": "notes.txt"})),
        ("fs.write", json!({"path": "x.txt", "content": "x"})),
        ("fs.delete", json!({"path": "notes.txt"})),
        ("shell.run", json!({"command": "cargo --version"})),
        ("http.fetch", json!({"url": "https://example.com"})),
        ("sys.detect_toolchains", json!({})),
    ] {
        let r = f.registry.invoke(&ctx, tool, args).await;
        assert_eq!(r.status, ToolStatus::Denied, "{tool}");
        assert_eq!(
            r.error.as_ref().unwrap().code,
            "permission_denied",
            "{tool}"
        );
        assert!(r.content.is_empty());
    }
    assert_eq!(
        runs.load(Ordering::SeqCst),
        0,
        "the tool body must not have run"
    );
    assert!(f.path("notes.txt").exists());
    assert!(!f.path("x.txt").exists());

    let rows = f.registry.audit().for_run(ctx.run_id).await.unwrap();
    assert_eq!(rows.len(), 7);
    assert!(rows.iter().all(
        |r| r.decision == AuditDecision::DeniedPermission && r.outcome == AuditOutcome::NotRun
    ));
    assert!(rows.iter().all(|r| r.employee_id == ctx.employee_id));

    // Holding a different permission, or a would-be wildcard, does not help.
    let ctx = f.ctx(&[perm::FS_LIST, "fs", "fs.*", "*"]);
    let r = f
        .registry
        .invoke(&ctx, "fs.read", json!({"path": "notes.txt"}))
        .await;
    assert_eq!(r.error.unwrap().code, "permission_denied");
}

#[tokio::test]
async fn models_are_only_shown_tools_the_employee_may_use() {
    let f = Fixture::new().await;
    assert_eq!(f.registry.descriptors().len(), 14);

    let ctx = f.ctx(&[perm::FS_READ, perm::FS_SEARCH]);
    let specs = f.registry.specs_for(&ctx.permissions);
    let names: Vec<&str> = specs.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, vec!["fs_read", "fs_search"]);
    assert!(specs.iter().all(|s| s.input_schema["type"] == "object"));
    assert!(
        specs[0]
            .name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-'),
        "provider-safe tool names"
    );
    assert!(f.registry.specs_for(&f.ctx(&[]).permissions).is_empty());

    // The cargo tools share one permission.
    let cargo = f
        .registry
        .specs_for(&f.ctx(&[perm::BUILD_CARGO]).permissions);
    assert_eq!(cargo.len(), 4);

    // The model-facing name resolves to the same tool.
    f.write("a.txt", "content");
    let r = f
        .registry
        .invoke(&ctx, "fs_read", json!({"path": "a.txt"}))
        .await;
    assert!(r.is_success(), "{r:?}");
    assert_eq!(r.tool, "fs.read");
}

#[tokio::test]
async fn risk_catalogue_matches_the_product_spec() {
    let f = Fixture::new().await;
    let risk = |id: &str| f.registry.get(id).unwrap().descriptor().risk;
    for id in [
        "fs.read",
        "fs.list",
        "fs.search",
        "http.fetch",
        "sys.detect_toolchains",
    ] {
        assert_eq!(
            risk(id),
            RiskLevel::Low,
            "{id}: reading and inspecting is low risk"
        );
    }
    for id in [
        "fs.write",
        "fs.edit",
        "fs.move",
        "shell.run",
        "cargo.build",
        "cargo.test",
        "cargo.clippy",
        "cargo.fmt",
    ] {
        assert_eq!(
            risk(id),
            RiskLevel::Medium,
            "{id}: editing and building is medium risk"
        );
    }
    assert_eq!(risk("fs.delete"), RiskLevel::High);
    let effect = |id: &str| f.registry.get(id).unwrap().descriptor().effect;
    assert_eq!(effect("fs.read"), Effect::Read);
    assert_eq!(effect("fs.write"), Effect::Write);
    assert_eq!(effect("shell.run"), Effect::External);
}

#[tokio::test]
async fn invalid_arguments_are_rejected_before_anything_runs() {
    let f = Fixture::new().await;
    let ctx = f.open_ctx(&[perm::FS_READ, perm::FS_WRITE]);
    let cases = [
        ("fs.read", json!({}), "missing required property \"path\""),
        ("fs.read", json!({"path": 42}), "expected \"string\""),
        (
            "fs.read",
            json!({"path": "a.txt", "start_line": 0}),
            "must be >= 1",
        ),
        (
            "fs.read",
            json!({"path": "a.txt", "start_line": "one"}),
            "expected \"integer\"",
        ),
        (
            "fs.read",
            json!({"path": "a.txt", "sudo": true}),
            "unknown property \"sudo\"",
        ),
        ("fs.read", json!({"path": ""}), "at least 1 characters"),
        ("fs.read", json!("a.txt"), "expected \"object\""),
        ("fs.read", json!(null), "expected \"object\""),
        (
            "fs.write",
            json!({"path": "x.txt"}),
            "missing required property \"content\"",
        ),
        (
            "fs.write",
            json!({"path": "x.txt", "content": ["not", "a", "string"]}),
            "expected \"string\"",
        ),
    ];
    for (tool, args, expected) in cases {
        let r = f.registry.invoke(&ctx, tool, args.clone()).await;
        assert_eq!(r.status, ToolStatus::Denied, "{tool} {args}");
        let e = r.error.unwrap();
        assert_eq!(e.code, "invalid_arguments", "{tool} {args}");
        assert!(e.message.contains(expected), "{tool} {args}: {}", e.message);
    }
    assert!(!f.path("x.txt").exists());
    let rows = f.registry.audit().for_run(ctx.run_id).await.unwrap();
    assert_eq!(rows.len(), 10);
    assert!(rows.iter().all(
        |r| r.decision == AuditDecision::InvalidArguments && r.outcome == AuditOutcome::NotRun
    ));

    assert!(
        f.registry
            .validate_args("fs.read", &json!({"path": "ok.txt"}))
            .is_ok()
    );
    assert!(matches!(
        f.registry.validate_args("fs.read", &json!({})),
        Err(ToolError::InvalidArguments(_))
    ));
    assert!(matches!(
        f.registry.validate_args("nope", &json!({})),
        Err(ToolError::UnknownTool(_))
    ));
}

#[tokio::test]
async fn oversized_arguments_are_rejected() {
    let mut f = Fixture::new().await;
    let (probe, runs) = Probe::new("test.echo", RiskLevel::Low, Behaviour::Echo);
    f.registry.register(probe).unwrap();
    let r = f
        .registry
        .invoke(&f.ctx(PROBE), "test.echo", json!({"msg": "m".repeat(5000)}))
        .await;
    assert_eq!(r.error.unwrap().code, "invalid_arguments");
    assert_eq!(runs.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn registration_rejects_bad_descriptors() {
    let mut f = Fixture::new().await;
    let (dup, _) = Probe::new("fs.read", RiskLevel::Low, Behaviour::Echo);
    assert!(matches!(
        f.registry.register(dup),
        Err(ToolError::Registration(_))
    ));

    // `fs_read` would collide with fs.read's model-facing name.
    let (collide, _) = Probe::new("fs_read", RiskLevel::Low, Behaviour::Echo);
    assert!(matches!(
        f.registry.register(collide),
        Err(ToolError::Registration(_))
    ));

    for bad_id in [
        "",
        "Has Space",
        "UPPER",
        ".leading",
        "trailing.",
        "semi;colon",
    ] {
        let (p, _) = Probe::new(bad_id, RiskLevel::Low, Behaviour::Echo);
        assert!(
            matches!(f.registry.register(p), Err(ToolError::Registration(_))),
            "{bad_id:?}"
        );
    }

    let (mut p, _) = Probe::new("test.schema", RiskLevel::Low, Behaviour::Echo);
    p.descriptor.input_schema =
        json!({"type": "object", "properties": {"x": {"type": "string", "pattern": ".*"}}});
    assert!(
        matches!(f.registry.register(p), Err(ToolError::Registration(ref m)) if m.contains("pattern"))
    );

    let (mut p, _) = Probe::new("test.noperm", RiskLevel::Low, Behaviour::Echo);
    p.descriptor.permission = String::new();
    assert!(matches!(
        f.registry.register(p),
        Err(ToolError::Registration(_))
    ));

    let (mut p, _) = Probe::new("test.notimeout", RiskLevel::Low, Behaviour::Echo);
    p.descriptor.timeout = Duration::ZERO;
    assert!(matches!(
        f.registry.register(p),
        Err(ToolError::Registration(_))
    ));
}
