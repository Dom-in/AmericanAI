//! The bounded repair loop.

use crate::common::*;
use aai_core::CoreError;
use aai_gateway::types::{ContentPart, Role};
use aai_planner::{CritiqueOutcome, PlannerConfig, PlannerError, SessionStatus};
use serde_json::json;

fn broken_plan(team: &Team) -> serde_json::Value {
    let mut plan = plan_json(team);
    plan["tasks"][1]["acceptance_criteria"] = json!(["Works correctly"]);
    plan["tasks"][2]["depends_on"] = json!(["sync", "ghost"]);
    plan
}

#[tokio::test]
async fn an_invalid_plan_is_repaired_on_the_second_attempt() {
    let h = quiet_harness().await;
    h.model.push_call("submit_plan", broken_plan(&h.team));
    h.model.push_call("submit_plan", plan_json(&h.team));

    let session = h
        .service
        .start_session(h.new_session(OBJECTIVE))
        .await
        .unwrap();
    assert_eq!(session.status, SessionStatus::AwaitingApproval);
    assert_eq!(
        session.revisions.len(),
        1,
        "the rejected output is not a revision"
    );
    assert_eq!(session.revisions[0].attempts, 2);
    assert_eq!(h.model.calls(), 2);

    // The second request carries the model's own output and the exact errors.
    let second = h.model.request(1);
    assert_eq!(second.messages.len(), 3);
    assert_eq!(second.messages[1].role, Role::Assistant);
    assert!(matches!(
        second.messages[1].content[0],
        ContentPart::ToolCall { .. }
    ));
    assert_eq!(second.messages[2].role, Role::Tool);
    let ContentPart::ToolResult {
        call_id,
        content,
        is_error,
    } = &second.messages[2].content[0]
    else {
        panic!("expected a tool result");
    };
    assert_eq!(call_id, "call-1");
    assert!(*is_error);
    assert!(
        content.contains(
            "1. task 'sync': acceptance criterion #1 (\"Works correctly\") is not checkable"
        ),
        "{content}"
    );
    assert!(
        content.contains("2. task 'e2e': depends on 'ghost', which does not exist"),
        "{content}"
    );
    assert!(content.contains("submit the complete corrected output again"));
    // The contract is offered again.
    assert_eq!(second.tools[0].name, "submit_plan");
}

#[tokio::test]
async fn the_loop_gives_up_after_the_configured_attempts() {
    let h = harness_with(PlannerConfig {
        max_attempts: 2,
        ..PlannerConfig::default()
    })
    .await;
    h.model.push_call("submit_plan", broken_plan(&h.team));
    h.model.push_call("submit_plan", broken_plan(&h.team));
    // Would be valid, but must never be asked for.
    h.model.push_call("submit_plan", plan_json(&h.team));

    let session = h
        .service
        .start_session(h.new_session(OBJECTIVE))
        .await
        .unwrap();
    assert_eq!(session.status, SessionStatus::Failed);
    assert!(
        session.revisions.is_empty(),
        "an invalid plan is never accepted"
    );
    let reason = session.failure_reason.unwrap();
    assert!(
        reason.contains("no valid output in 2 attempt(s)"),
        "{reason}"
    );
    assert!(reason.contains("depends on 'ghost'"), "{reason}");
    assert_eq!(
        h.model.calls(),
        2,
        "no third attempt and no critique of a failed plan"
    );

    // Nothing can be approved or applied.
    assert!(
        h.service
            .approve(session.id, owner(), Default::default())
            .await
            .is_err()
    );
    assert!(h.service.apply(session.id).await.is_err());
    assert_eq!(h.sink.counts(), (0, 0, 0));

    // A failed session can be tried again.
    h.model.push_call("submit_critique", critique_json());
    let session = h.service.resume(session.id).await.unwrap();
    assert_eq!(session.status, SessionStatus::AwaitingApproval);
    assert!(session.failure_reason.is_none());
    assert_eq!(session.revisions.len(), 1);
}

#[tokio::test]
async fn output_that_is_not_the_contract_is_fed_back_too() {
    let h = quiet_harness().await;
    h.model.push(text_response(
        "Sure! Here is a plan: first we build the editor, then sync.",
    ));
    h.model
        .push_call("grant_admin_access", json!({"to": "everyone"}));
    h.model.push_call("submit_plan", plan_json(&h.team));

    let session = h
        .service
        .start_session(h.new_session(OBJECTIVE))
        .await
        .unwrap();
    assert_eq!(session.status, SessionStatus::AwaitingApproval);
    assert_eq!(session.revisions[0].attempts, 3);

    let second = h.model.request(1);
    assert_eq!(second.messages[2].role, Role::User);
    assert!(
        second.messages[2]
            .text()
            .contains("not a single valid JSON object")
    );
    // A repair carries only the pinned context, the last output and its
    // errors, never the earlier attempts.
    let third = h.model.request(2);
    assert_eq!(third.messages.len(), 3);
    let ContentPart::ToolResult { content, .. } = &third.messages[2].content[0] else {
        panic!("expected a tool result");
    };
    assert!(content.contains("you called the tool 'grant_admin_access', which does not exist"));
}

#[tokio::test]
async fn a_schema_violation_names_the_field() {
    let h = harness_with(PlannerConfig {
        max_attempts: 1,
        critique: false,
        ..PlannerConfig::default()
    })
    .await;
    let mut plan = plan_json(&h.team);
    plan["tasks"][0]["permissions_to_grant"] = json!(["admin"]);
    h.model.push_call("submit_plan", plan);

    let session = h
        .service
        .start_session(h.new_session(OBJECTIVE))
        .await
        .unwrap();
    assert_eq!(session.status, SessionStatus::Failed);
    let reason = session.failure_reason.unwrap();
    assert!(reason.contains("does not match the schema"), "{reason}");
    assert!(
        reason.contains("unknown field `permissions_to_grant`"),
        "{reason}"
    );
}

#[tokio::test]
async fn a_provider_failure_fails_the_session_and_can_be_resumed() {
    let h = quiet_harness().await;
    h.model
        .push_error(CoreError::Provider("rate limited".into()));

    let err = h
        .service
        .start_session(h.new_session(OBJECTIVE))
        .await
        .unwrap_err();
    assert!(matches!(err, PlannerError::Model(_)), "{err}");
    assert_eq!(CoreError::from(err).code(), "provider");

    let sessions = h.service.sessions(h.team.company).await.unwrap();
    assert_eq!(sessions.len(), 1);
    assert_eq!(sessions[0].status, SessionStatus::Failed);
    assert!(
        sessions[0]
            .failure_reason
            .as_ref()
            .unwrap()
            .contains("rate limited")
    );

    h.model.push_call("submit_plan", plan_json(&h.team));
    let session = h.service.resume(sessions[0].id).await.unwrap();
    assert_eq!(session.status, SessionStatus::AwaitingApproval);
}

#[tokio::test]
async fn an_unusable_critique_is_recorded_and_does_not_fail_the_plan() {
    let h = harness_with(PlannerConfig {
        max_attempts: 2,
        ..PlannerConfig::default()
    })
    .await;
    h.model.push_call("submit_plan", plan_json(&h.team));
    // Unknown checklist item, then a finding about a task that does not exist.
    h.model.push_call("submit_critique", json!({
        "findings": [{"check": "vibes", "severity": "warning", "task_keys": [], "message": "Feels off"}],
        "verdict": "accept"
    }));
    h.model.push_call("submit_critique", json!({
        "findings": [{"check": "granularity", "severity": "blocker", "task_keys": ["nope"], "message": "Too big"}],
        "verdict": "accept"
    }));

    let session = h
        .service
        .start_session(h.new_session(OBJECTIVE))
        .await
        .unwrap();
    assert_eq!(session.status, SessionStatus::AwaitingApproval);
    match &session.revisions[0].critique {
        CritiqueOutcome::Unavailable { reason } => {
            assert!(reason.contains("task 'nope' does not exist"), "{reason}");
            assert!(
                reason.contains("verdict is \"accept\" although a finding is a blocker"),
                "{reason}"
            );
        }
        other => panic!("expected an unavailable critique, got {other:?}"),
    }
    let feedback = h.model.request(2);
    let ContentPart::ToolResult { content, .. } = &feedback.messages[2].content[0] else {
        panic!("expected a tool result");
    };
    assert!(content.contains("'vibes' is not a checklist item"));
}
