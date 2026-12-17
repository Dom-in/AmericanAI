use crate::common::{Harness, emp};
use aai_comms::{
    Announcement, ApprovalDecision, ApprovalRequest, Blocker, CommsError, CompletionReport,
    Confidence, Escalation, HandoverNotice, ImplementationNote, MessageKind, MessagePayload,
    Participant, ProgressUpdate, Question, ResearchFinding, ReviewRequest, ReviewResult,
    SystemNotice, TaskAssignment,
};
use aai_core::id::{EmployeeId, MessageId, TaskId};
use chrono::{TimeZone, Utc};
use std::collections::BTreeSet;

/// One fully populated payload per message kind, authored by `author`.
fn every_payload(author: EmployeeId, peer: EmployeeId, task: TaskId) -> Vec<MessagePayload> {
    let me = Participant::Employee(author);
    let them = Participant::Employee(peer);
    vec![
        MessagePayload::Chat,
        MessagePayload::TaskAssignment(TaskAssignment {
            task,
            assignee: peer,
            assigned_by: me,
            title: "Add retry with backoff".into(),
            instructions: "Cover 429 and 5xx.".into(),
            deadline: Some(Utc.with_ymd_and_hms(2026, 4, 1, 9, 30, 0).unwrap()),
        }),
        MessagePayload::ProgressUpdate(ProgressUpdate {
            task: Some(task),
            percent_complete: Some(40),
            summary: "Backoff implemented".into(),
            next_steps: vec!["jitter".into(), "tests".into()],
        }),
        MessagePayload::ResearchFinding(ResearchFinding {
            task: Some(task),
            topic: "Provider rate limits".into(),
            finding: "Limits reset every 60 seconds".into(),
            sources: vec!["https://example.com/limits".into()],
            confidence: Some(Confidence::High),
        }),
        MessagePayload::ImplementationNote(ImplementationNote {
            task: Some(task),
            summary: "Moved retry into the HTTP layer".into(),
            files: vec!["src/http.rs".into()],
            decisions: vec!["cap at 5 attempts".into()],
        }),
        MessagePayload::Question(Question {
            task: Some(task),
            question: "Is 5 attempts acceptable?".into(),
            addressed_to: Some(them),
            blocking: true,
        }),
        MessagePayload::Blocker(Blocker {
            task: Some(task),
            description: "No sandbox credentials".into(),
            needs: Some("an API key".into()),
        }),
        MessagePayload::ReviewRequest(ReviewRequest {
            task: Some(task),
            reviewer: them,
            summary: "Retry layer ready".into(),
            artifacts: vec!["branch:retry".into()],
        }),
        MessagePayload::ReviewResult(ReviewResult {
            task: Some(task),
            request: Some(MessageId::new()),
            approved: false,
            findings: vec!["missing jitter".into(), "no test for 429".into()],
        }),
        MessagePayload::ApprovalRequest(ApprovalRequest {
            task: Some(task),
            approver: Participant::Owner,
            action: "Deploy to production".into(),
            justification: "All checks pass".into(),
            risk: Some("high".into()),
        }),
        MessagePayload::ApprovalDecision(ApprovalDecision {
            task: Some(task),
            request: Some(MessageId::new()),
            approved: true,
            decided_by: me,
            comment: "Go ahead".into(),
        }),
        MessagePayload::CompletionReport(CompletionReport {
            task: Some(task),
            summary: "Retry shipped".into(),
            deliverables: vec!["src/http.rs".into()],
            evidence: vec!["cargo test: 41 passed".into()],
        }),
        MessagePayload::Escalation(Escalation {
            from: author,
            to: them,
            reason: "Blocked for two days".into(),
            task: Some(task),
        }),
        MessagePayload::HandoverNotice(HandoverNotice {
            run_id: "run-0193".into(),
            from_model: "provider-a/large".into(),
            to_model: "provider-b/medium".into(),
            reason: "quota exhausted".into(),
            task: Some(task),
        }),
        MessagePayload::Announcement(Announcement {
            title: "Release freeze on Friday".into(),
        }),
        MessagePayload::SystemNotice(SystemNotice {
            code: Some("model_switched".into()),
            details: serde_json::json!({"attempt": 2, "tags": ["a", "b"]}),
        }),
    ]
}

#[tokio::test]
async fn every_message_kind_round_trips_its_typed_payload() {
    let h = Harness::new().await;
    let (author, me) = emp();
    let (peer, _) = emp();
    let task = TaskId::new();
    let payloads = every_payload(author, peer, task);

    let covered: BTreeSet<MessageKind> = payloads.iter().map(MessagePayload::kind).collect();
    assert_eq!(
        covered,
        MessageKind::ALL.into_iter().collect(),
        "the fixture must cover every kind"
    );

    for payload in payloads {
        let kind = payload.kind();
        let posted = h
            .comms
            .comment_on_task(
                task,
                me,
                &format!("body for {}", kind.as_str()),
                payload.clone(),
            )
            .await
            .unwrap();
        assert_eq!(posted.kind, kind);
        assert_eq!(posted.payload, payload, "{kind:?} as returned by post");

        let read_back = h.comms.get_message(posted.id, me).await.unwrap();
        assert_eq!(
            read_back.payload, payload,
            "{kind:?} read back from storage"
        );
        assert_eq!(read_back.payload.task(), payload.task());

        // The stored JSON is the bare struct, usable by other tools.
        let (stored_kind, stored): (String, String) =
            sqlx::query_as("SELECT kind, payload FROM comms_messages WHERE id = ?")
                .bind(posted.id.to_string())
                .fetch_one(h.db.pool())
                .await
                .unwrap();
        assert_eq!(stored_kind, kind.as_str());
        let value: serde_json::Value = serde_json::from_str(&stored).unwrap();
        assert_eq!(value.is_null(), kind == MessageKind::Chat);

        // And the tagged JSON form the UI receives round-trips as well.
        let wire = serde_json::to_string(&read_back).unwrap();
        let from_wire: aai_comms::Message = serde_json::from_str(&wire).unwrap();
        assert_eq!(from_wire, read_back);
    }
    assert_eq!(
        h.comms.task_discussion(task).await.unwrap().len(),
        MessageKind::ALL.len()
    );
}

#[tokio::test]
async fn structured_messages_without_prose_get_a_readable_body() {
    let h = Harness::new().await;
    let (_, me) = emp();
    let task = TaskId::new();
    let result = MessagePayload::ReviewResult(ReviewResult {
        task: Some(task),
        request: None,
        approved: false,
        findings: vec!["missing jitter".into()],
    });
    let posted = h.comms.comment_on_task(task, me, "", result).await.unwrap();
    assert_eq!(posted.body, "changes requested; findings: missing jitter");

    // A system notice with neither prose nor a code has nothing to say.
    let empty = MessagePayload::SystemNotice(SystemNotice {
        code: None,
        details: serde_json::Value::Null,
    });
    assert!(matches!(
        h.comms
            .comment_on_task(task, Participant::System, "", empty)
            .await,
        Err(CommsError::Invalid(_))
    ));
}

#[tokio::test]
async fn structured_messages_cannot_be_forged_in_someone_elses_name() {
    let h = Harness::new().await;
    let (author, me) = emp();
    let (other, them) = emp();
    let task = TaskId::new();

    let forged_escalation = MessagePayload::Escalation(Escalation {
        from: other,
        to: Participant::Owner,
        reason: "x".into(),
        task: None,
    });
    assert!(matches!(
        h.comms
            .comment_on_task(task, me, "x", forged_escalation.clone())
            .await,
        Err(CommsError::PermissionDenied(_))
    ));
    let forged_decision = MessagePayload::ApprovalDecision(ApprovalDecision {
        task: None,
        request: None,
        approved: true,
        decided_by: Participant::Owner,
        comment: String::new(),
    });
    assert!(matches!(
        h.comms
            .comment_on_task(task, me, "approved", forged_decision)
            .await,
        Err(CommsError::PermissionDenied(_))
    ));
    let forged_assignment = MessagePayload::TaskAssignment(TaskAssignment {
        task,
        assignee: author,
        assigned_by: them,
        title: "t".into(),
        instructions: String::new(),
        deadline: None,
    });
    assert!(matches!(
        h.comms
            .comment_on_task(task, me, "do it", forged_assignment)
            .await,
        Err(CommsError::PermissionDenied(_))
    ));

    // The system records such messages on behalf of others.
    h.comms
        .comment_on_task(task, Participant::System, "recorded", forged_escalation)
        .await
        .unwrap();
}
