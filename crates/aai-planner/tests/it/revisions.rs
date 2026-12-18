//! Open questions, owner feedback, revisions and the diff between them.

use crate::common::*;
use aai_planner::prompts::REVISION_INSTRUCTION;
use aai_planner::{
    Answer, OwnerApproval, PlannerError, Producer, RevisionInput, SessionStatus, TaskChange,
};
use serde_json::json;

fn plan_with_question(team: &Team) -> serde_json::Value {
    let mut plan = plan_json(team);
    plan["open_questions"] = json!([
        {"key": "backend", "question": "Should sync use our own server or a third-party service?", "blocks": ["sync", "e2e"]},
        {"key": "name", "question": "Is there a product name yet?", "blocks": []}
    ]);
    plan
}

/// The second revision: sync is redefined, the e2e test is replaced by two tasks.
fn revised_plan(team: &Team) -> serde_json::Value {
    let mut plan = plan_with_question(team);
    // The model tries to answer the question itself; only the owner's answer counts.
    plan["open_questions"][0]["answer"] = json!("the model's own guess");
    plan["open_questions"][0]["blocks"] = json!(["sync"]);
    plan["tasks"][1]["title"] = json!("Implement note sync against the company server");
    plan["tasks"][1]["priority"] = json!("high");
    let tasks = plan["tasks"].as_array_mut().unwrap();
    tasks.pop();
    tasks.push(task_json("server", "Set up the sync server", "sync", &[]));
    let mut conflict = task_json(
        "conflicts",
        "Test sync conflict handling",
        "sync",
        &["sync", "server"],
    );
    conflict["kind"] = json!("testing");
    tasks.push(conflict);
    plan["tasks"][1]["depends_on"] = json!(["editor", "server"]);
    plan["summary"] =
        json!("A Windows note-taking app that syncs through the company's own server.");
    plan
}

#[tokio::test]
async fn blocking_questions_hold_the_plan_until_the_owner_answers() {
    let h = quiet_harness().await;
    h.model
        .push_call("submit_plan", plan_with_question(&h.team));

    let session = h
        .service
        .start_session(h.new_session(OBJECTIVE))
        .await
        .unwrap();
    assert_eq!(session.status, SessionStatus::NeedsAnswers);
    let plan = &session.revisions[0].plan;
    let blocking: Vec<&str> = plan.blocking_questions().map(|q| q.key.as_str()).collect();
    assert_eq!(
        blocking,
        vec!["backend"],
        "a question that blocks nothing does not hold the plan"
    );

    // It cannot be approved or applied while a blocking question is open.
    let err = h
        .service
        .approve(session.id, owner(), OwnerApproval::Required)
        .await
        .unwrap_err();
    assert!(matches!(err, PlannerError::InvalidState { .. }), "{err}");
    assert!(err.to_string().contains("needs_answers"));
    assert!(matches!(
        h.service.apply(session.id).await.unwrap_err(),
        PlannerError::ApprovalRequired(_)
    ));

    // Answers must be about real questions and say something.
    let answer = |q: &str, a: &str| RevisionInput {
        by: owner(),
        feedback: None,
        answers: vec![Answer {
            question: q.into(),
            answer: a.into(),
        }],
        address_critique: false,
    };
    assert!(matches!(
        h.service
            .revise(session.id, answer("pricing", "free"))
            .await
            .unwrap_err(),
        PlannerError::Invalid(_)
    ));
    assert!(matches!(
        h.service
            .revise(session.id, answer("backend", "  "))
            .await
            .unwrap_err(),
        PlannerError::Invalid(_)
    ));
    assert_eq!(h.model.calls(), 1, "invalid input never reaches the model");

    h.model.push_call("submit_plan", revised_plan(&h.team));
    let session = h
        .service
        .revise(
            session.id,
            RevisionInput {
                by: owner(),
                feedback: Some("Split testing from the server work.".into()),
                answers: vec![Answer {
                    question: "backend".into(),
                    answer: "Our own server".into(),
                }],
                address_critique: false,
            },
        )
        .await
        .unwrap();
    assert_eq!(session.status, SessionStatus::AwaitingApproval);
    assert_eq!(session.revisions.len(), 2);
    assert_eq!(
        session.answers.get("backend").map(String::as_str),
        Some("Our own server")
    );
    assert!(session.pending_input.is_none());

    let rev = &session.revisions[1];
    assert_eq!(rev.number, 2);
    assert_eq!(
        rev.produced_by,
        Producer::Revision {
            by: owner(),
            feedback: Some("Split testing from the server work.".into()),
            answered: vec!["backend".into()],
            addressed_critique: false,
        }
    );
    // The owner's answer is attached, not the model's.
    assert_eq!(
        rev.plan.open_questions[0].answer.as_deref(),
        Some("Our own server")
    );
    assert_eq!(rev.plan.open_questions[1].answer, None);
    // The first revision is kept in full.
    assert_eq!(session.revisions[0].plan.tasks.len(), 3);
    assert_eq!(session.revisions[0].plan.open_questions[0].answer, None);

    // The revision prompt shows the previous plan, the feedback and the answer as data.
    let text = user_text(&h.model.request(1));
    assert!(text.contains("<<<UNTRUSTED_DATA previous_plan>>>"));
    assert!(
        text.contains("<<<UNTRUSTED_DATA owner_feedback>>>\nSplit testing from the server work.")
    );
    assert!(text.contains("question backend: Should sync use our own server or a third-party service?\nanswer: Our own server"));
    assert!(text.contains(REVISION_INSTRUCTION));

    let diff = h.service.diff(session.id, 1, 2).await.unwrap();
    assert_eq!(diff.tasks_added, vec!["server", "conflicts"]);
    assert_eq!(diff.tasks_removed, vec!["e2e"]);
    assert_eq!(
        diff.tasks_changed,
        vec![TaskChange {
            key: "sync".into(),
            fields: vec!["title".into(), "priority".into(), "depends_on".into()],
        }]
    );
    assert_eq!(diff.questions_answered, vec!["backend"]);
    assert!(diff.questions_added.is_empty() && diff.questions_removed.is_empty());
    assert!(diff.milestones_changed.is_empty());
    assert!(diff.overview_changed);
    assert!(h.service.diff(session.id, 1, 1).await.unwrap().is_empty());
    assert!(matches!(
        h.service.diff(session.id, 1, 7).await.unwrap_err(),
        PlannerError::NotFound {
            entity: "plan revision",
            ..
        }
    ));

    // The approved revision is the latest one, and that is what gets applied.
    let session = h
        .service
        .approve(session.id, owner(), OwnerApproval::Required)
        .await
        .unwrap();
    assert_eq!(session.approval.as_ref().unwrap().revision, 2);
    h.service.apply(session.id).await.unwrap();
    let titles = h.sink.task_titles();
    assert_eq!(titles.len(), 4);
    assert!(titles.contains(&"Set up the sync server".to_string()));
    assert!(!titles.contains(&"Write the sync end-to-end test".to_string()));
    // 'sync' was listed before 'server' but depends on it: prerequisites are created first.
    let pos = |t: &str| titles.iter().position(|x| x == t).unwrap();
    assert!(pos("Set up the sync server") < pos("Implement note sync against the company server"));
}

#[tokio::test]
async fn a_revision_needs_something_to_revise_with() {
    let h = quiet_harness().await;
    h.model.push_call("submit_plan", plan_json(&h.team));
    let session = h
        .service
        .start_session(h.new_session(OBJECTIVE))
        .await
        .unwrap();

    let empty = RevisionInput {
        by: owner(),
        feedback: Some("  ".into()),
        answers: vec![],
        address_critique: false,
    };
    assert!(matches!(
        h.service.revise(session.id, empty).await.unwrap_err(),
        PlannerError::Invalid(_)
    ));
    // No critique was run, so there is none to address.
    let critique = RevisionInput {
        by: owner(),
        feedback: None,
        answers: vec![],
        address_critique: true,
    };
    assert!(
        h.service
            .revise(session.id, critique)
            .await
            .unwrap_err()
            .to_string()
            .contains("no critique")
    );
}

#[tokio::test]
async fn reviewer_findings_can_be_sent_back_for_a_revision() {
    let h = harness().await;
    h.model.push_call("submit_plan", plan_json(&h.team));
    h.model.push_call("submit_critique", critique_json());
    let session = h
        .service
        .start_session(h.new_session(OBJECTIVE))
        .await
        .unwrap();

    let mut second = plan_json(&h.team);
    let mut package = task_json("package", "Package the Windows installer", "sync", &["e2e"]);
    package["kind"] = json!("release");
    second["tasks"].as_array_mut().unwrap().push(package);
    h.model.push_call("submit_plan", second);
    h.model.push_call(
        "submit_critique",
        json!({"findings": [], "verdict": "accept"}),
    );

    let input = RevisionInput {
        by: owner(),
        feedback: None,
        answers: vec![],
        address_critique: true,
    };
    let session = h.service.revise(session.id, input).await.unwrap();
    assert_eq!(session.revisions.len(), 2);
    assert!(matches!(
        session.revisions[1].produced_by,
        Producer::Revision {
            addressed_critique: true,
            ..
        }
    ));
    let text = user_text(&h.model.request(2));
    assert!(text.contains("<<<UNTRUSTED_DATA reviewer_findings>>>"));
    assert!(text.contains(
        "testing_and_release (tasks: e2e): There is no task for packaging an installer."
    ));
    assert_eq!(
        h.service.diff(session.id, 1, 2).await.unwrap().tasks_added,
        vec!["package"]
    );
}

#[tokio::test]
async fn a_failed_redraft_keeps_the_earlier_revision_and_the_input() {
    let h = harness_with(aai_planner::PlannerConfig {
        max_attempts: 1,
        critique: false,
        ..Default::default()
    })
    .await;
    h.model.push_call("submit_plan", plan_json(&h.team));
    let session = h
        .service
        .start_session(h.new_session(OBJECTIVE))
        .await
        .unwrap();

    h.model.push(text_response("I would rather not."));
    let input = RevisionInput {
        by: owner(),
        feedback: Some("Add a packaging task.".into()),
        answers: vec![],
        address_critique: false,
    };
    let session = h.service.revise(session.id, input.clone()).await.unwrap();
    assert_eq!(session.status, SessionStatus::Failed);
    assert_eq!(session.revisions.len(), 1);
    assert_eq!(session.pending_input, Some(input));

    // Resuming replays the same feedback.
    h.model.push_call("submit_plan", plan_json(&h.team));
    let session = h.service.resume(session.id).await.unwrap();
    assert_eq!(session.status, SessionStatus::AwaitingApproval);
    assert_eq!(session.revisions.len(), 2);
    assert!(user_text(&h.model.request(2)).contains("Add a packaging task."));
}
