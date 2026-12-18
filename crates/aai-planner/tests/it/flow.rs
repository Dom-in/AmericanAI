//! The whole loop with a scripted model: objective -> plan -> critique ->
//! approval -> apply.

use crate::common::*;
use aai_core::id::CompanyId;
use aai_core::{CoreError, EventBus, EventKind};
use aai_planner::{
    CritiqueOutcome, OwnerApproval, OwnerSource, PlannerConfig, PlannerError, PlannerService,
    Producer, SessionStatus, StructuredOutput, TaskKind, plan_schema,
};
use aai_storage::Db;

#[tokio::test]
async fn a_valid_plan_goes_from_objective_to_created_work() {
    let h = harness().await;
    let mut events = h.bus.subscribe();
    h.model.push_call("submit_plan", plan_json(&h.team));
    h.model.push_call("submit_critique", critique_json());

    let session = h
        .service
        .start_session(h.new_session(OBJECTIVE))
        .await
        .unwrap();
    assert_eq!(session.status, SessionStatus::AwaitingApproval);
    assert_eq!(session.objective, OBJECTIVE);
    assert_eq!(session.revisions.len(), 1);
    let rev = &session.revisions[0];
    assert_eq!(rev.number, 1);
    assert_eq!(rev.attempts, 1);
    assert_eq!(rev.model.as_deref(), Some("scripted-1"));
    assert!(matches!(rev.produced_by, Producer::InitialDraft { .. }));
    assert_eq!(rev.plan.objective, OBJECTIVE);
    assert_eq!(rev.plan.tasks.len(), 3);
    let sync = rev.plan.task("sync").unwrap();
    assert_eq!(sync.owner_id(), Some(h.team.bob));
    assert_eq!(
        sync.suggested_owner.as_ref().unwrap().resolved_by,
        Some(OwnerSource::Resolver)
    );
    assert_eq!(
        rev.plan
            .task("editor")
            .unwrap()
            .suggested_owner
            .as_ref()
            .unwrap()
            .resolved_by,
        Some(OwnerSource::Model)
    );
    match &rev.critique {
        CritiqueOutcome::Completed { critique, model } => {
            assert_eq!(critique.findings.len(), 1);
            assert_eq!(model.as_deref(), Some("scripted-1"));
        }
        other => panic!("expected a completed critique, got {other:?}"),
    }

    // The contract went out as the request's single tool, with the plan schema.
    let request = h.model.request(0);
    assert_eq!(request.tools.len(), 1);
    assert_eq!(request.tools[0].name, "submit_plan");
    assert_eq!(request.tools[0].input_schema, plan_schema());
    assert!(request.json_schema.is_none());
    assert_eq!(request.model, "", "the model choice is left to the router");
    let text = user_text(&request);
    assert!(text.contains(OBJECTIVE));
    assert!(
        text.contains(&h.team.bob.to_string()),
        "the roster is shown with ids"
    );
    assert!(
        !text.contains("Dan"),
        "people who are not employed are not offered"
    );
    assert!(text.contains("Company website"));
    assert_eq!(h.model.request(1).tools[0].name, "submit_critique");

    // Nothing exists before approval.
    assert_eq!(h.sink.counts(), (0, 0, 0));

    let session = h
        .service
        .approve(session.id, owner(), OwnerApproval::Required)
        .await
        .unwrap();
    assert_eq!(session.status, SessionStatus::Approved);
    assert_eq!(session.approval.as_ref().unwrap().revision, 1);

    let report = h.service.apply(session.id).await.unwrap();
    assert!(!report.already_applied);
    assert_eq!(
        report.created_now, 6,
        "one project, two milestones, three tasks"
    );
    assert_eq!(report.tasks.len(), 3);
    assert_eq!(report.milestones.len(), 2);

    assert_eq!(
        h.sink.log(),
        vec![
            "create_project Windows Notes",
            "create_milestone Local notes",
            "create_milestone Sync",
            "create_task Build the note editor",
            "create_task Implement note sync",
            "create_task Write the sync end-to-end test",
            "release_plan 3",
        ]
    );
    let (editor_id, editor) = h.sink.task("Build the note editor");
    let (sync_id, sync) = h.sink.task("Implement note sync");
    let (_, e2e) = h.sink.task("Write the sync end-to-end test");
    assert!(editor.dependencies.is_empty());
    assert_eq!(sync.dependencies, vec![editor_id]);
    assert_eq!(e2e.dependencies, vec![sync_id]);
    assert_eq!(editor.assignee, Some(h.team.bob));
    assert_eq!(e2e.assignee, Some(h.team.cy));
    assert_eq!(e2e.kind, TaskKind::Testing);
    assert_eq!(editor.milestone.as_deref(), Some("ms-1"));
    assert_eq!(e2e.milestone.as_deref(), Some("ms-2"));
    assert_eq!(editor.project, Some(report.project));
    assert_eq!(editor.acceptance_criteria.len(), 2);
    assert_eq!(editor.required_tools, vec!["fs.write", "build.run"]);
    assert!(editor.hold.is_none());
    assert_eq!(
        editor.origin.uri(),
        format!("planner://session/{}/task/editor", session.id)
    );
    {
        let state = h.sink.state.lock().unwrap();
        assert_eq!(state.projects[0].1.objectives, vec![OBJECTIVE.to_string()]);
        assert_eq!(state.milestones[1].1.order, 1);
        assert_eq!(state.milestones[1].1.exit_criteria.len(), 1);
    }

    let session = h.service.session(session.id).await.unwrap();
    assert_eq!(session.status, SessionStatus::Applied);
    assert_eq!(session.project, Some(report.project));

    let event = events.recv().await.unwrap();
    assert_eq!(event.kind, EventKind::ProjectUpdated);
    assert_eq!(event.payload["action"], "plan_applied");
    assert_eq!(event.payload["source"], "planner");
    assert_eq!(event.payload["task_ids"].as_array().unwrap().len(), 3);

    assert_eq!(h.service.sessions(h.team.company).await.unwrap().len(), 1);
}

#[tokio::test]
async fn without_a_model_nothing_is_planned() {
    let db = Db::open_in_memory().await.unwrap();
    let (team, snapshot) = team();
    insert_company(&db, team.company).await;
    let service = PlannerService::new(db, EventBus::new(16), PlannerConfig::default())
        .with_company_view(FakeView::new(snapshot));

    let err = service
        .start_session(aai_planner::NewSession {
            company: team.company,
            requested_by: owner(),
            objective: OBJECTIVE.into(),
            context: vec![],
        })
        .await
        .unwrap_err();
    assert!(
        matches!(err, PlannerError::NotConfigured("planner model", _)),
        "{err}"
    );
    assert!(err.to_string().contains("no planner model configured"));
    assert_eq!(CoreError::from(err).code(), "internal");
    // No session was stored and no plan was invented.
    assert!(service.sessions(team.company).await.unwrap().is_empty());
}

#[tokio::test]
async fn bad_input_is_refused_before_anything_is_stored() {
    let h = harness().await;
    let err = h
        .service
        .start_session(h.new_session("   "))
        .await
        .unwrap_err();
    assert!(matches!(err, PlannerError::Invalid(_)));

    let mut unknown = h.new_session(OBJECTIVE);
    unknown.company = CompanyId::new();
    let err = h.service.start_session(unknown).await.unwrap_err();
    assert!(matches!(
        err,
        PlannerError::NotFound {
            entity: "company",
            ..
        }
    ));
    assert_eq!(CoreError::from(err).code(), "not_found");

    assert_eq!(h.model.calls(), 0);
    assert!(h.service.sessions(h.team.company).await.unwrap().is_empty());
}

#[tokio::test]
async fn the_schema_can_be_passed_as_json_schema_and_answered_as_text() {
    let h = harness_with(PlannerConfig {
        critique: false,
        structured_output: StructuredOutput::JsonSchema,
        model: Some("planner-large".into()),
        max_output_tokens: Some(9000),
        ..PlannerConfig::default()
    })
    .await;
    let fenced = format!("```json\n{}\n```", plan_json(&h.team));
    h.model.push(text_response(&fenced));

    let session = h
        .service
        .start_session(h.new_session(OBJECTIVE))
        .await
        .unwrap();
    assert_eq!(session.status, SessionStatus::AwaitingApproval);
    assert_eq!(session.revisions[0].critique, CritiqueOutcome::NotRequested);

    let request = h.model.request(0);
    assert!(request.tools.is_empty());
    assert_eq!(request.json_schema, Some(plan_schema()));
    assert_eq!(request.model, "planner-large");
    assert_eq!(request.max_tokens, Some(9000));
}

#[tokio::test]
async fn a_large_roster_is_truncated_with_an_explicit_note() {
    let h = harness_with(PlannerConfig {
        critique: false,
        context_budget_tokens: 1_500,
        ..PlannerConfig::default()
    })
    .await;
    h.view.update(|s| {
        let template = s.roster[1].clone();
        for i in 0..200 {
            let mut m = template.clone();
            m.id = aai_core::id::EmployeeId::new();
            m.name = format!("Engineer {i:03}");
            s.roster.push(m);
        }
    });
    h.model.push_call("submit_plan", plan_json(&h.team));

    let session = h
        .service
        .start_session(h.new_session(OBJECTIVE))
        .await
        .unwrap();
    assert_eq!(session.status, SessionStatus::AwaitingApproval);

    let text = user_text(&h.model.request(0));
    assert!(
        text.contains("[TRUNCATED:"),
        "the prompt says what was left out"
    );
    assert!(text.contains("of 203 employees shown"));
    assert!(!text.contains("Engineer 199"));
    // Senior people come first, so the CEO is always in.
    assert!(text.contains("name=Ada"));
    assert!(
        aai_planner::context::estimate_tokens(&text) < 3_000,
        "the context stays near its budget"
    );

    // The truncation is recorded on the revision for the reviewer.
    let notes = &session.revisions[0].notes;
    assert_eq!(notes.len(), 1);
    assert!(notes[0].starts_with("roster: [TRUNCATED:"), "{notes:?}");

    // Validation still knows the whole roster: an owner the model never saw is fine.
    assert!(
        session.revisions[0]
            .plan
            .tasks
            .iter()
            .all(|t| t.owner_id().is_some())
    );
}
