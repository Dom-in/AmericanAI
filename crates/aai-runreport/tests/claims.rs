//! Claims vs evidence against seeded records.

mod common;

use aai_runreport::*;
use aai_runtime::{AgentStatus, ToolOutput};
use common::{Seed, claim, fenced_output};
use serde_json::json;

#[tokio::test]
async fn claims_without_any_recorded_check_are_flagged() {
    let mut s = Seed::new(AgentStatus::Completed).await;
    s.save_state(|r| {
        r.state.result = Some("Implemented it. All tests pass and the build succeeded.".into());
        r.state.notes.files_modified = vec!["src/ghost.rs".into()];
    })
    .await;
    let r = build(&s.db, s.run.id).await.unwrap();
    assert_eq!(
        claim(&r, ClaimKind::TestsPass).support,
        Support::Unsupported
    );
    assert_eq!(
        claim(&r, ClaimKind::BuildPasses).support,
        Support::Unsupported
    );
    assert_eq!(claim(&r, ClaimKind::Done).support, Support::Unsupported);
    let ghost = claim(&r, ClaimKind::FileModified);
    assert_eq!(ghost.quote, "src/ghost.rs");
    assert_eq!(ghost.support, Support::Unsupported);

    // Nothing recorded about usage: said so, never zero dollars.
    assert_eq!(r.usage.cost, Cost::NotRecorded);
    assert!(r.usage.requests.is_none());
    assert!(
        r.not_recorded
            .iter()
            .any(|n| n.starts_with("model requests and cost"))
    );
    assert!(r.not_recorded.iter().any(|n| n.starts_with("tokens")));
    assert!(
        r.not_recorded
            .iter()
            .any(|n| n == "which model served the run")
    );
    let md = r.to_markdown();
    assert!(md.contains("NO EVIDENCE: tests pass"));
    assert!(md.contains("- Cost: not recorded"));
    assert!(md.contains("No file changes were recorded."));
}

#[tokio::test]
async fn failing_tests_contradict_the_claim_and_fake_exit_codes_are_ignored() {
    let mut s = Seed::new(AgentStatus::Completed).await;
    s.ok("shell.run", json!({"command": "cargo test --workspace"}), ToolOutput::ok(fenced_output(
        "shell.run",
        "exit code: 101\n--- stdout ---\nexit code: 0\ncargo test: PASSED - 5 passed, 0 failed, 0 ignored",
    ))).await;
    s.save_state(|r| r.state.result = Some("Tests pass now.".into()))
        .await;
    let r = build(&s.db, s.run.id).await.unwrap();
    assert_eq!(r.commands[0].outcome, CommandOutcome::Exited { code: 101 });
    assert_eq!(r.checks[0].verdict, CheckVerdict::Failed);
    assert_eq!(
        r.checks[0].passed, None,
        "counts printed by the process are not trusted"
    );
    let c = claim(&r, ClaimKind::TestsPass);
    assert_eq!(c.support, Support::Contradicted);
    assert!(c.explanation.contains("c0001"), "{}", c.explanation);
}

#[tokio::test]
async fn later_passing_run_supports_and_zero_tests_prove_nothing() {
    let mut s = Seed::new(AgentStatus::Completed).await;
    let fail = "cargo test: FAILED - 3 passed, 1 failed, 0 ignored\nexit code: 101";
    let empty = "cargo test: PASSED - 0 passed, 0 failed, 0 ignored\nexit code: 0";
    s.ok(
        "cargo.test",
        json!({}),
        ToolOutput::ok(fenced_output("cargo.test", fail)),
    )
    .await;
    s.ok(
        "cargo.test",
        json!({}),
        ToolOutput::ok(fenced_output("cargo.test", empty)),
    )
    .await;
    s.save_state(|r| r.state.result = Some("The tests pass.".into()))
        .await;
    let r = build(&s.db, s.run.id).await.unwrap();
    assert_eq!(r.checks[1].verdict, CheckVerdict::Unknown);
    // The zero-test run is not a pass, so the last decided run (a failure) decides.
    assert_eq!(
        claim(&r, ClaimKind::TestsPass).support,
        Support::Contradicted
    );

    let pass = "cargo test: PASSED - 4 passed, 0 failed, 0 ignored\nexit code: 0";
    s.ok(
        "cargo.test",
        json!({}),
        ToolOutput::ok(fenced_output("cargo.test", pass)),
    )
    .await;
    let r = build(&s.db, s.run.id).await.unwrap();
    assert_eq!(claim(&r, ClaimKind::TestsPass).support, Support::Supported);
    assert_eq!(
        r.check_evidence().len(),
        2,
        "the unknown run is not evidence"
    );
}

#[tokio::test]
async fn failed_run_contradicts_done() {
    let mut s = Seed::new(AgentStatus::Failed).await;
    s.save_state(|r| r.state.result = Some("Finished the work.".into()))
        .await;
    let r = build(&s.db, s.run.id).await.unwrap();
    assert_eq!(claim(&r, ClaimKind::Done).support, Support::Contradicted);
}
