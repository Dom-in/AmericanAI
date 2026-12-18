//! Sessions and replans survive closing and reopening the database.

use crate::common::*;
use aai_core::EventBus;
use aai_planner::{
    Answer, OwnerApproval, PlannerConfig, PlannerService, RevisionInput, SessionStatus,
};
use aai_storage::Db;
use serde_json::json;

#[tokio::test]
async fn a_session_continues_after_the_database_is_reopened() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("americanai.db");
    let (team, snapshot) = team();
    let config = PlannerConfig {
        max_attempts: 1,
        ..PlannerConfig::default()
    };

    // --- first run: draft, and get interrupted while applying ---
    let (session_id, before) = {
        let db = Db::open(&path).await.unwrap();
        insert_company(&db, team.company).await;
        let model = ScriptedModel::new();
        let sink = FakeSink::new();
        let service = PlannerService::new(db.clone(), EventBus::new(16), config.clone())
            .with_model(model.clone())
            .with_company_view(FakeView::new(snapshot.clone()))
            .with_sink(sink.clone());

        let mut plan = plan_json(&team);
        plan["open_questions"] = json!([{"key": "backend", "question": "Own server or third party?", "blocks": ["sync"]}]);
        // A draft with a blocking question is not final: it is not reviewed.
        model.push_call("submit_plan", plan.clone());
        let session = service
            .start_session(aai_planner::NewSession {
                company: team.company,
                requested_by: owner(),
                objective: OBJECTIVE.into(),
                context: vec![aai_planner::ContextDocument {
                    title: "brief".into(),
                    text: "Offline first.".into(),
                }],
            })
            .await
            .unwrap();
        assert_eq!(session.status, SessionStatus::NeedsAnswers);

        model.push_call("submit_plan", plan);
        model.push_call("submit_critique", critique_json());
        let session = service
            .revise(
                session.id,
                RevisionInput {
                    by: owner(),
                    feedback: None,
                    answers: vec![Answer {
                        question: "backend".into(),
                        answer: "Own server".into(),
                    }],
                    address_critique: false,
                },
            )
            .await
            .unwrap();
        assert_eq!(session.status, SessionStatus::AwaitingApproval);
        db.close().await;
        (session.id, session)
    };

    // --- second run: a new process sees exactly the same session ---
    let (sink, after_crash) = {
        let db = Db::open(&path).await.unwrap();
        let sink = FakeSink::new();
        let service = PlannerService::new(db.clone(), EventBus::new(16), config.clone())
            .with_company_view(FakeView::new(snapshot.clone()))
            .with_sink(sink.clone());

        let loaded = service.session(session_id).await.unwrap();
        assert_eq!(loaded, before, "every field of the session round-trips");
        assert_eq!(loaded.revisions.len(), 2);
        assert_eq!(loaded.context[0].text, "Offline first.");
        assert_eq!(
            loaded.revisions[1].plan.open_questions[0].answer.as_deref(),
            Some("Own server")
        );
        assert!(matches!(
            loaded.revisions[0].critique,
            aai_planner::CritiqueOutcome::Skipped { .. }
        ));
        assert!(loaded.revisions[1].critique.critique().is_some());

        // Approval and a partial apply need no model.
        service
            .approve(session_id, owner(), OwnerApproval::Required)
            .await
            .unwrap();
        sink.state.lock().unwrap().fail_task_create = Some(3);
        assert!(service.apply(session_id).await.is_err());
        assert_eq!(sink.counts(), (1, 2, 2));
        let session = service.session(session_id).await.unwrap();
        db.close().await;
        (sink, session)
    };
    assert_eq!(after_crash.status, SessionStatus::Approved);

    // --- third run: the apply resumes from the persisted key -> id map ---
    let db = Db::open(&path).await.unwrap();
    let service = PlannerService::new(db.clone(), EventBus::new(16), config)
        .with_company_view(FakeView::new(snapshot))
        .with_sink(sink.clone());
    let report = service.apply(session_id).await.unwrap();
    assert_eq!(report.created_now, 1);
    assert_eq!(report.reused, 5);
    assert_eq!(sink.counts(), (1, 2, 3));

    let session = service.session(session_id).await.unwrap();
    assert_eq!(session.status, SessionStatus::Applied);
    assert_eq!(session.project, Some(report.project));
    assert!(service.apply(session_id).await.unwrap().already_applied);
    db.close().await;
}

#[tokio::test]
async fn a_draft_interrupted_mid_flight_is_resumed() {
    let h = quiet_harness().await;
    h.model.push_call("submit_plan", plan_json(&h.team));
    let session = h
        .service
        .start_session(h.new_session(OBJECTIVE))
        .await
        .unwrap();

    // Simulate a process that died while drafting a revision: the session is
    // left `drafting` with its input recorded.
    let pending = serde_json::to_string(&RevisionInput {
        by: owner(),
        feedback: Some("Add a packaging task.".into()),
        answers: vec![],
        address_critique: false,
    })
    .unwrap();
    aai_storage::sqlx::query(
        "UPDATE planner_sessions SET status = 'drafting', pending_input = ? WHERE id = ?",
    )
    .bind(pending)
    .bind(session.id.to_string())
    .execute(h.db.pool())
    .await
    .unwrap();

    let stuck = h.service.session(session.id).await.unwrap();
    assert_eq!(stuck.status, SessionStatus::Drafting);
    // A drafting session can be neither approved nor applied.
    assert!(
        h.service
            .approve(session.id, owner(), OwnerApproval::Required)
            .await
            .is_err()
    );
    assert!(h.service.apply(session.id).await.is_err());

    h.model.push_call("submit_plan", plan_json(&h.team));
    let session = h.service.resume(session.id).await.unwrap();
    assert_eq!(session.status, SessionStatus::AwaitingApproval);
    assert_eq!(session.revisions.len(), 2);
    assert!(user_text(&h.model.request(1)).contains("Add a packaging task."));
    // Resuming a session that is not drafting or failed is refused.
    assert!(h.service.resume(session.id).await.is_err());
}

#[tokio::test]
async fn replans_are_persisted() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("americanai.db");
    let (team, snapshot) = team();
    let task = aai_core::id::TaskId::new();
    let request = aai_planner::ReplanRequest {
        company: team.company,
        requested_by: owner(),
        trigger: aai_planner::ReplanTrigger::Blocked,
        task: aai_planner::TaskSnapshot {
            id: task,
            project: None,
            milestone: None,
            title: "Implement note sync".into(),
            description: String::new(),
            status: "blocked".into(),
            kind: aai_planner::TaskKind::Feature,
            priority: aai_planner::Priority::Normal,
            acceptance_criteria: vec![],
            required_skills: vec![],
            required_tools: vec![],
            depends_on: vec![],
            assignee: None,
        },
        failure: aai_planner::FailureReport {
            category: "environment".into(),
            message: "Waiting for a hosting decision.".into(),
        },
        history: vec![],
        related: vec![],
    };

    let id = {
        let db = Db::open(&path).await.unwrap();
        insert_company(&db, team.company).await;
        let model = ScriptedModel::new();
        model.push_call("submit_replan", json!({
            "rationale": "Only the owner can decide.",
            "change": {"action": "escalate", "question": "Which hosting provider should the sync server use?", "options": []}
        }));
        let service = PlannerService::new(db.clone(), EventBus::new(16), PlannerConfig::default())
            .with_model(model)
            .with_company_view(FakeView::new(snapshot.clone()));
        let record = service.propose_replan(request.clone()).await.unwrap();
        db.close().await;
        record.id
    };

    let db = Db::open(&path).await.unwrap();
    let sink = FakeSink::new();
    let service = PlannerService::new(db.clone(), EventBus::new(16), PlannerConfig::default())
        .with_sink(sink.clone());
    let record = service.replan(id).await.unwrap();
    assert_eq!(record.request, request);
    assert_eq!(
        record.proposal.as_ref().unwrap().change.action(),
        "escalate"
    );
    assert_eq!(service.replans_for(task).await.unwrap().len(), 1);

    service
        .approve_replan(id, owner(), OwnerApproval::Required)
        .await
        .unwrap();
    service.apply_replan(id).await.unwrap();
    assert_eq!(sink.log().len(), 1);
    db.close().await;
}
