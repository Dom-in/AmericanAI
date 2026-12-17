use crate::common::{Harness, emp};
use aai_comms::{
    ApprovalDecision, ApprovalRequest, Blocker, Channel, CommsError, CommsResult, CommsService,
    CompletionReport, Message, MessagePayload, NewMessage, Participant, ReviewResult,
    StructuredSummariser, Summariser,
};
use async_trait::async_trait;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

#[tokio::test]
async fn structured_summary_extracts_decisions_blockers_and_completions() {
    let h = Harness::new().await;
    let (a_id, a) = emp();
    let (b_id, b) = emp();
    let team = h.team("t", &[a_id, b_id]).await;

    assert!(
        h.comms
            .summarise_channel(team.id, 1)
            .await
            .unwrap()
            .is_none(),
        "nothing to summarise yet"
    );

    let first = h
        .comms
        .post(NewMessage::chat(team.id, a, "Morning"))
        .await
        .unwrap();
    h.comms
        .post(NewMessage::chat(team.id, b, "Morning!"))
        .await
        .unwrap();
    let blocker = MessagePayload::Blocker(Blocker {
        task: None,
        description: "CI runner is offline".into(),
        needs: Some("ops to restart it".into()),
    });
    h.comms
        .post(NewMessage::structured(team.id, a, "Blocked", blocker))
        .await
        .unwrap();
    let request = MessagePayload::ApprovalRequest(ApprovalRequest {
        task: None,
        approver: Participant::Owner,
        action: "Upgrade the database".into(),
        justification: String::new(),
        risk: None,
    });
    h.comms
        .post(NewMessage::structured(team.id, a, "Need approval", request))
        .await
        .unwrap();
    let decision = MessagePayload::ApprovalDecision(ApprovalDecision {
        task: None,
        request: None,
        approved: true,
        decided_by: Participant::Owner,
        comment: "after the release".into(),
    });
    h.comms
        .post(NewMessage::structured(
            team.id,
            Participant::Owner,
            "Approved",
            decision,
        ))
        .await
        .unwrap();
    let review = MessagePayload::ReviewResult(ReviewResult {
        task: None,
        request: None,
        approved: false,
        findings: vec!["no tests".into()],
    });
    h.comms
        .post(NewMessage::structured(team.id, b, "Reviewed", review))
        .await
        .unwrap();
    let done = MessagePayload::CompletionReport(CompletionReport {
        task: None,
        summary: "Login page shipped".into(),
        deliverables: vec!["web/login".into()],
        evidence: vec![],
    });
    let last = h
        .comms
        .post(NewMessage::structured(team.id, b, "Done", done))
        .await
        .unwrap();

    // Below the threshold nothing happens.
    assert!(
        h.comms
            .summarise_channel(team.id, 8)
            .await
            .unwrap()
            .is_none()
    );

    let summary = h
        .comms
        .summarise_channel(team.id, 5)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(summary.generator, "structured");
    assert_eq!(summary.channel_id, team.id);
    assert_eq!(
        (
            summary.from_message_id,
            summary.to_message_id,
            summary.message_count
        ),
        (first.id, last.id, 7)
    );
    assert_eq!((summary.from_seq, summary.to_seq), (first.seq, last.seq));
    assert_eq!(
        summary.summary,
        "7 messages from 3 participants (chat 2, blocker 1, review_result 1, approval_request 1, approval_decision 1, completion_report 1).\n\
         Decisions:\n\
         - approved by owner: after the release\n\
         - changes requested; findings: no tests\n\
         Blockers:\n\
         - CI runner is offline; needs: ops to restart it\n\
         Completions:\n\
         - Login page shipped; deliverables: web/login\n\
         Pending requests:\n\
         - approval requested from owner: Upgrade the database"
    );

    // Ranges never overlap: only new messages are covered next time.
    assert!(
        h.comms
            .summarise_channel(team.id, 1)
            .await
            .unwrap()
            .is_none()
    );
    let next = h
        .comms
        .post(NewMessage::chat(team.id, a, "Afternoon"))
        .await
        .unwrap();
    let second = h
        .comms
        .summarise_channel(team.id, 1)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        (
            second.from_message_id,
            second.to_message_id,
            second.message_count
        ),
        (next.id, next.id, 1)
    );
    assert_eq!(second.summary, "1 messages from 1 participants (chat 1).");

    assert_eq!(
        h.comms
            .latest_summary(team.id, a)
            .await
            .unwrap()
            .unwrap()
            .id,
        second.id
    );
    let all = h.comms.list_summaries(team.id, a).await.unwrap();
    assert_eq!(
        all.iter().map(|s| s.id).collect::<Vec<_>>(),
        vec![summary.id, second.id]
    );
    assert!(all[0].to_seq < all[1].from_seq);
}

#[test]
fn structured_rendering_is_deterministic() {
    assert_eq!(
        StructuredSummariser::render(&[]),
        "0 messages from 0 participants ()."
    );
}

/// Stands in for a model-backed summariser.
struct ModelSummariser {
    fail: AtomicBool,
}

#[async_trait]
impl Summariser for ModelSummariser {
    fn name(&self) -> &str {
        "test-model"
    }

    async fn summarise(&self, channel: &Channel, messages: &[Message]) -> CommsResult<String> {
        if self.fail.load(Ordering::SeqCst) {
            return Err(CommsError::Summariser("model unavailable".into()));
        }
        Ok(format!(
            "{}: {}",
            channel.name,
            messages
                .iter()
                .map(|m| m.body.as_str())
                .collect::<Vec<_>>()
                .join(" / ")
        ))
    }
}

#[tokio::test]
async fn an_application_summariser_can_be_plugged_in() {
    let h = Harness::new().await;
    let model = Arc::new(ModelSummariser {
        fail: AtomicBool::new(false),
    });
    let comms = CommsService::builder(h.db.clone(), h.bus.clone(), h.dir.clone())
        .config(h.comms.config().clone())
        .summariser(model.clone())
        .clock(h.clock.as_clock())
        .build();
    let (a_id, a) = emp();
    let team = h.team("standup", &[a_id]).await;
    comms
        .post(NewMessage::chat(team.id, a, "alpha"))
        .await
        .unwrap();
    comms
        .post(NewMessage::chat(team.id, a, "beta"))
        .await
        .unwrap();

    let summary = comms.summarise_channel(team.id, 1).await.unwrap().unwrap();
    assert_eq!(summary.generator, "test-model");
    assert_eq!(summary.summary, "standup: alpha / beta");

    // A failing summariser is reported and stores nothing, so the range is retried later.
    comms
        .post(NewMessage::chat(team.id, a, "gamma"))
        .await
        .unwrap();
    model.fail.store(true, Ordering::SeqCst);
    assert!(matches!(
        comms.summarise_channel(team.id, 1).await,
        Err(CommsError::Summariser(_))
    ));
    assert_eq!(comms.list_summaries(team.id, a).await.unwrap().len(), 1);
    model.fail.store(false, Ordering::SeqCst);
    assert_eq!(
        comms
            .summarise_channel(team.id, 1)
            .await
            .unwrap()
            .unwrap()
            .summary,
        "standup: gamma"
    );
}
