//! Stopped runs, fallbacks, usage attribution, gaps, errors and caps.

mod common;

use aai_core::id::{AccountId, EmployeeId, RunId};
use aai_gateway::Message;
use aai_runreport::*;
use aai_runtime::{AgentStatus, ExecutionStatus, HandoverReason, ToolEffect, ToolOutput};
use chrono::Duration;
use common::{Seed, claim, model};
use serde_json::json;

#[tokio::test]
async fn stopped_run_uses_last_message_and_lists_unconfirmed_and_held_work() {
    let mut s = Seed::new(AgentStatus::Paused).await;
    s.message(&Message::assistant("I think everything is done."))
        .await;
    s.message(&Message::user("continue")).await;
    s.exec(
        "fs.write",
        json!({"path": "x.rs"}),
        ToolEffect::Write,
        ExecutionStatus::Uncertain,
        None,
    )
    .await;
    s.exec(
        "cargo.test",
        json!({}),
        ToolEffect::External,
        ExecutionStatus::AwaitingApproval,
        Some(ToolOutput::held("waiting for approval", "ap1")),
    )
    .await;
    s.exec(
        "shell.run",
        json!({"command": "cargo build"}),
        ToolEffect::External,
        ExecutionStatus::Failed,
        Some(ToolOutput::error(
            "REJECTED: a person reviewed this `shell.run` call and rejected it.",
        )),
    )
    .await;
    s.exec(
        "shell.run",
        json!({"command": "cargo test"}),
        ToolEffect::External,
        ExecutionStatus::Failed,
        Some(ToolOutput::error("ERROR [policy_denied]: not allowed")),
    )
    .await;
    s.exec(
        "shell.run",
        json!({"command": "cargo test"}),
        ToolEffect::External,
        ExecutionStatus::Failed,
        Some(ToolOutput::error(
            "ERROR [timeout]: took too long\nexit code: 0",
        )),
    )
    .await;
    s.approval("ap1", "cargo.test", "pending", None).await;
    s.approval("ap2", "shell.run", "rejected", None).await;
    s.save_state(|r| r.state.status_reason = Some("paused by the owner".into()))
        .await;

    let r = build(&s.db, s.run.id).await.unwrap();
    assert!(!r.outcome.finished);
    assert_eq!(
        r.outcome.stop_reason.as_deref(),
        Some("paused by the owner")
    );
    assert!(r.timing.finished_at.is_none());
    assert!(r.not_recorded.iter().any(|n| n.starts_with("an end time")));

    let c = r.employee_claim.as_ref().unwrap();
    assert_eq!(c.source, ClaimSource::LastMessage);
    assert_eq!(c.text, "I think everything is done.");
    assert_eq!(claim(&r, ClaimKind::Done).support, Support::Unsupported);

    assert_eq!(r.tool_calls.uncertain, 1);
    assert_eq!(r.tool_calls.awaiting_approval, 1);
    assert_eq!(r.unconfirmed.len(), 2);
    assert!(
        r.files.is_empty(),
        "an uncertain write is not a recorded change"
    );

    let outcomes: Vec<&CommandOutcome> = r.commands.iter().map(|c| &c.outcome).collect();
    assert_eq!(
        outcomes,
        vec![
            &CommandOutcome::NotRun,
            &CommandOutcome::NotRun,
            &CommandOutcome::Refused {
                code: "policy_denied".into()
            },
            &CommandOutcome::Errored {
                code: "timeout".into()
            },
        ]
    );
    assert_eq!(r.checks.len(), 1, "only the timed-out test ran at all");
    assert_eq!(r.checks[0].verdict, CheckVerdict::Unknown);

    assert_eq!(r.approvals.len(), 2);
    assert_eq!(r.approvals[1].status, "rejected");
    assert_eq!(r.approvals[1].decision_note.as_deref(), Some("not now"));
    let md = r.to_markdown();
    assert!(md.contains("## Operations with an unconfirmed outcome"));
    assert!(md.contains("the employee's last message (no final answer was delivered)"));
    assert!(md.contains("## Not recorded"));
}

#[tokio::test]
async fn fallback_switches_and_partly_priced_usage() {
    let mut s = Seed::new(AgentStatus::Completed).await;
    let (a, b) = (AccountId::new(), AccountId::new());
    s.account(a, "Anthropic").await;
    let first = model(a, "big", "Anthropic");
    let second = model(b, "local-7b", "Ollama");
    s.handover(
        HandoverReason::UsageLimit {
            detail: "quota".into(),
        },
        Some(first.clone()),
        Duration::minutes(3),
    )
    .await;
    s.handover(
        HandoverReason::Paused,
        Some(second.clone()),
        Duration::minutes(5),
    )
    .await;
    s.usage(a, "big", Duration::minutes(1), Some(0.5), true)
        .await;
    s.usage(a, "big", Duration::minutes(2), None, false).await;
    s.usage(b, "local-7b", Duration::minutes(4), None, true)
        .await;
    // Not this run: another employee, and outside the window.
    s.usage_for(
        EmployeeId::new(),
        s.run.task_id,
        a,
        "big",
        Duration::minutes(1),
        Some(9.0),
        true,
    )
    .await;
    s.usage(a, "big", Duration::minutes(30), Some(9.0), true)
        .await;
    s.save_state(|r| {
        r.state.current_model = Some(second.clone());
        r.state.model_switches = 1;
        r.state.result = Some("Here is the summary.".into());
    })
    .await;

    let r = build(&s.db, s.run.id).await.unwrap();
    let h = &r.models.handovers;
    assert_eq!(h.len(), 2);
    assert!(h[0].is_fallback && !h[1].is_fallback);
    assert_eq!(h[0].from_model.as_ref().unwrap().model_id, "big");
    assert_eq!(h[0].next_model.as_ref().unwrap().model_id, "local-7b");
    assert_eq!(r.models.switches_counted, 1);
    let seen: Vec<_> = r
        .models
        .models_seen
        .iter()
        .map(|m| {
            (
                m.model.model_id.as_str(),
                m.requests,
                m.failed_requests,
                m.model.provider.as_deref(),
            )
        })
        .collect();
    assert_eq!(
        seen,
        vec![("big", 2, 1, Some("Anthropic")), ("local-7b", 1, 0, None)]
    );
    assert_eq!(
        r.usage.cost,
        Cost::PartlyPriced {
            known_usd: 0.5,
            unpriced_requests: 2
        }
    );
    assert!(r.claims_vs_evidence.is_empty());
    let md = r.to_markdown();
    assert!(md.contains("fallback: Anthropic / big"));
    assert!(md.contains("at least $0.5000 (2 request(s) unpriced, not included)"));
    assert!(md.contains("unknown provider / local-7b"));
}

#[tokio::test]
async fn unpriced_usage_is_never_shown_as_free() {
    let s = Seed::new(AgentStatus::Failed).await;
    s.usage(AccountId::new(), "m", Duration::minutes(1), None, true)
        .await;
    let r = build(&s.db, s.run.id).await.unwrap();
    assert_eq!(r.usage.cost, Cost::Unpriced { requests: 1 });
    assert!(
        r.to_markdown()
            .contains("- Cost: unpriced (1 request(s), no known price)")
    );
}

#[tokio::test]
async fn approved_write_without_a_kept_file_list_is_a_gap() {
    let mut s = Seed::new(AgentStatus::Completed).await;
    s.ok(
        "fs.write",
        json!({"path": "a"}),
        ToolOutput::ok(
            "A person approved this `fs.write` call and it was run once (outcome: success).",
        ),
    )
    .await;
    let r = build(&s.db, s.run.id).await.unwrap();
    assert!(r.files.is_empty());
    assert!(
        r.not_recorded
            .iter()
            .any(|n| n.contains("did not record which files")),
        "{:?}",
        r.not_recorded
    );
}

#[tokio::test]
async fn missing_run_and_corrupt_records_are_errors() {
    let s = Seed::new(AgentStatus::Completed).await;
    let missing = RunId::new();
    assert!(
        matches!(build(&s.db, missing).await, Err(ReportError::RunNotFound(id)) if id == missing)
    );

    sqlx::query("INSERT INTO tool_executions (run_id, call_id, tool, arguments, effect, status, started_at) VALUES (?, 'bad', 'fs.read', '{}', 'read', 'exploded', ?)")
        .bind(s.run.id.to_string())
        .bind(aai_storage::ts(s.start))
        .execute(s.db.pool())
        .await
        .unwrap();
    let err = build(&s.db, s.run.id).await.unwrap_err();
    assert!(err.to_string().contains("execution status"), "{err}");
}

#[tokio::test]
async fn long_runs_are_capped_and_say_so() {
    let mut s = Seed::new(AgentStatus::Completed).await;
    for _ in 0..=MAX_EXECUTIONS {
        s.exec(
            "fs.read",
            json!({}),
            ToolEffect::Read,
            ExecutionStatus::Succeeded,
            Some(ToolOutput::ok("x")),
        )
        .await;
    }
    let r = build(&s.db, s.run.id).await.unwrap();
    assert_eq!(r.tool_calls.total, MAX_EXECUTIONS as usize);
    assert_eq!(r.truncated.len(), 1);
    assert!(r.to_markdown().contains("## Incomplete lists"));
}
