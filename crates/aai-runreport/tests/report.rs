mod common;

use aai_core::id::AccountId;
use aai_runreport::*;
use aai_runtime::{AgentStatus, ToolOutput};
use chrono::Duration;
use common::{Seed, claim, fenced_output, files, model};
use serde_json::json;

async fn productive_run() -> Seed {
    let mut s = Seed::new(AgentStatus::Completed).await;
    s.ok(
        "fs.write",
        json!({"path": "src/config.rs", "content": "x"}),
        files(
            ToolOutput::ok("created src/config.rs (1 bytes)"),
            &["src/config.rs"],
        ),
    )
    .await;
    s.ok(
        "fs_write",
        json!({"path": "README.md", "content": "y"}),
        files(
            ToolOutput::ok("overwrote README.md (1 bytes)"),
            &["README.md"],
        ),
    )
    .await;
    s.ok(
        "fs.edit",
        json!({"path": "src/config.rs"}),
        files(
            ToolOutput::ok("replaced 1 occurrence(s) in src/config.rs"),
            &["src/config.rs"],
        ),
    )
    .await;
    s.ok(
        "fs.delete",
        json!({"path": "old.txt"}),
        files(ToolOutput::ok("deleted file old.txt"), &["old.txt"]),
    )
    .await;
    s.ok(
        "fs.move",
        json!({"from": "a.rs", "to": "b.rs"}),
        files(ToolOutput::ok("moved a.rs to b.rs"), &["a.rs", "b.rs"]),
    )
    .await;
    s.ok(
        "fs.read",
        json!({"path": "Cargo.toml"}),
        ToolOutput::ok("[package]"),
    )
    .await;
    s.ok("cargo.test", json!({"package": "demo"}), ToolOutput::ok(fenced_output(
        "cargo.test",
        "cargo test -p demo: PASSED - 12 passed, 0 failed, 1 ignored\nexit code: 0\n--- stdout ---\nok",
    ))).await;
    s.ok(
        "shell.run",
        json!({"command": "cargo clippy --all-targets -- -D warnings"}),
        ToolOutput::ok(fenced_output(
            "shell.run",
            "exit code: 0\n--- stderr ---\nFinished",
        )),
    )
    .await;
    s.ok(
        "shell.run",
        json!({"program": "git", "args": ["status", "--short"]}),
        ToolOutput::ok(fenced_output(
            "shell.run",
            "exit code: 0\n--- stdout ---\n M a",
        )),
    )
    .await;
    let acct = AccountId::new();
    s.account(acct, "Anthropic").await;
    s.usage(acct, "claude-x", Duration::minutes(1), Some(0.25), true)
        .await;
    s.usage(acct, "claude-x", Duration::minutes(2), Some(0.5), true)
        .await;
    s.save_state(|r| {
        r.state.result =
            Some("Added the parser. All tests pass and clippy is clean. The task is done.".into());
        r.state.current_model = Some(model(acct, "claude-x", "Anthropic"));
        r.state.input_tokens = 200;
        r.state.output_tokens = 40;
    })
    .await;
    s
}

#[tokio::test]
async fn completed_run_reports_files_commands_checks_and_cost() {
    let s = productive_run().await;
    let r = build(&s.db, s.run.id).await.unwrap();

    assert_eq!(r.outcome.status, AgentStatus::Completed);
    assert!(r.outcome.finished);
    assert_eq!(r.timing.wall_clock_secs, 9 * 60);
    assert_eq!(r.tool_calls.total, 9);
    assert_eq!(r.tool_calls.succeeded, 9);

    let kinds = |p: &str| {
        r.files
            .iter()
            .find(|f| f.path == p)
            .unwrap()
            .changes
            .clone()
    };
    assert_eq!(
        kinds("src/config.rs"),
        vec![FileChangeKind::Created, FileChangeKind::Changed]
    );
    assert_eq!(
        kinds("README.md"),
        vec![FileChangeKind::Changed],
        "provider-safe tool name"
    );
    assert_eq!(kinds("old.txt"), vec![FileChangeKind::Deleted]);
    assert_eq!(kinds("a.rs"), vec![FileChangeKind::MovedAway]);
    assert_eq!(kinds("b.rs"), vec![FileChangeKind::MovedHere]);
    assert!(
        r.files.iter().all(|f| f.path != "Cargo.toml"),
        "reads are not changes"
    );

    assert_eq!(r.commands.len(), 3);
    assert_eq!(r.commands[0].command, "cargo test -p demo");
    assert_eq!(r.commands[0].outcome, CommandOutcome::Exited { code: 0 });
    assert_eq!(r.commands[0].duration_ms, Some(1500));
    assert_eq!(r.commands[2].command, "git status --short");

    assert_eq!(r.checks.len(), 2, "git status is not a check");
    assert_eq!(r.checks[0].kind, CheckKind::Test);
    assert_eq!(r.checks[0].verdict, CheckVerdict::Passed);
    assert_eq!(
        (r.checks[0].passed, r.checks[0].failed, r.checks[0].ignored),
        (Some(12), Some(0), Some(1))
    );
    assert_eq!(r.checks[1].kind, CheckKind::Lint);
    assert_eq!(r.checks[1].verdict, CheckVerdict::Passed);

    assert_eq!(r.usage.cost, Cost::Priced { usd: 0.75 });
    assert_eq!(r.usage.requests.as_ref().unwrap().requests, 2);
    assert_eq!(r.usage.input_tokens, 200);
    assert_eq!(
        r.models.models_seen[0].model.provider.as_deref(),
        Some("Anthropic")
    );

    let c = r.employee_claim.as_ref().unwrap();
    assert_eq!(c.source, ClaimSource::FinalResult);
    assert_eq!(claim(&r, ClaimKind::TestsPass).support, Support::Supported);
    assert_eq!(claim(&r, ClaimKind::LintClean).support, Support::Supported);
    assert_eq!(claim(&r, ClaimKind::Done).support, Support::Supported);
    assert!(r.not_recorded.is_empty(), "{:?}", r.not_recorded);
    assert!(r.truncated.is_empty());
}

#[tokio::test]
async fn markdown_has_every_section_and_labels_the_claim() {
    let s = productive_run().await;
    let md = build(&s.db, s.run.id).await.unwrap().to_markdown();
    for h in [
        "# Run report: Add a \\*parser\\* for the config",
        "## Outcome",
        "## Model and usage",
        "## Tool calls",
        "## Files",
        "## Commands",
        "## Checks",
        "## Approvals",
        "## The employee's claim (not evidence)",
        "## Claims vs evidence",
    ] {
        assert!(md.contains(h), "missing {h:?} in\n{md}");
    }
    assert!(md.contains("It is the employee's claim, not a verified fact."));
    assert!(md.contains("~~~text\nAdded the parser."));
    assert!(md.contains("- Cost: $0.7500"));
    assert!(md.contains("Tests `cargo test -p demo`: PASSED (12 passed, 0 failed, 1 ignored)"));
    assert!(md.contains("SUPPORTED: tests pass"));
    assert!(!md.contains("## Not recorded"));
}

#[tokio::test]
async fn report_round_trips_through_json_and_feeds_the_task_engine() {
    let s = productive_run().await;
    let r = build(&s.db, s.run.id).await.unwrap();
    let back: RunReport = serde_json::from_str(&serde_json::to_string(&r).unwrap()).unwrap();
    assert_eq!(back, r);

    let ev = r.check_evidence();
    assert_eq!(ev.len(), 2);
    assert!(ev.iter().all(|e| e.passed && e.criterion_index.is_none()));
    assert_eq!(ev[0].kind, aai_tasks::EvidenceKind::Test);
    assert_eq!(
        ev[0].reference.as_deref(),
        Some(format!("run:{}/call:c0007", r.run_id).as_str())
    );

    let cr = r.completion_report();
    assert!(cr.summary.contains("completed"));
    assert_eq!(cr.what_changed.len(), r.files.len());
    assert_eq!(cr.how_verified.len(), 2);
    assert!(cr.follow_ups.is_empty());
}
