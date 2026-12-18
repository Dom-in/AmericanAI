//! Re-planning blocked or failed tasks: proposals, validation, bounds, apply.

use crate::common::*;
use aai_core::EventKind;
use aai_core::id::{ProjectId, TaskId};
use aai_gateway::types::ContentPart;
use aai_planner::{
    FailureReport, HistoryEntry, OwnerApproval, PlannerActor, PlannerConfig, PlannerError,
    RelatedTask, ReplanChange, ReplanRequest, ReplanStatus, ReplanTrigger, TaskHold, TaskKind,
    TaskSnapshot,
};
use serde_json::{Value, json};

struct Existing {
    /// The task that failed.
    task: TaskId,
    /// What it waits for.
    dep: TaskId,
    /// A task waiting for the failed one.
    downstream: TaskId,
    /// An unrelated task of the same project.
    other: TaskId,
    project: ProjectId,
}

fn request(h: &Harness) -> (Existing, ReplanRequest) {
    let e = Existing {
        task: TaskId::new(),
        dep: TaskId::new(),
        downstream: TaskId::new(),
        other: TaskId::new(),
        project: ProjectId::new(),
    };
    h.sink.state.lock().unwrap().known_tasks = vec![e.task, e.dep, e.downstream, e.other];
    let related = |id, title: &str, deps: Vec<TaskId>| RelatedTask {
        id,
        title: title.into(),
        status: "planned".into(),
        depends_on: deps,
        assignee: None,
    };
    let request = ReplanRequest {
        company: h.team.company,
        requested_by: PlannerActor::Employee { id: h.team.ada },
        trigger: ReplanTrigger::Failed,
        task: TaskSnapshot {
            id: e.task,
            project: Some(e.project),
            milestone: Some("ms-7".into()),
            title: "Implement note sync".into(),
            description: "Two-way sync of notes between devices.".into(),
            status: "failed".into(),
            kind: TaskKind::Feature,
            priority: aai_planner::Priority::High,
            acceptance_criteria: vec![
                "A note edited on one device appears on a second device within 10 seconds".into(),
            ],
            required_skills: vec!["rust".into()],
            required_tools: vec!["fs.write".into()],
            depends_on: vec![e.dep],
            assignee: Some(h.team.bob),
        },
        failure: FailureReport {
            category: "planning".into(),
            message: "There is no server to sync against; the integration test cannot connect."
                .into(),
        },
        history: vec![HistoryEntry {
            at: aai_core::now(),
            event: "attempt 1 failed: connection refused".into(),
        }],
        related: vec![
            related(e.dep, "Build the note editor", vec![]),
            related(e.downstream, "Write the sync end-to-end test", vec![e.task]),
            related(e.other, "Write the user guide", vec![]),
        ],
    };
    (e, request)
}

fn new_task(key: &str, title: &str, depends_on: Vec<String>) -> Value {
    let deps: Vec<&str> = depends_on.iter().map(String::as_str).collect();
    let mut t = task_json(key, title, "", &deps);
    t.as_object_mut().unwrap().remove("milestone");
    t
}

fn prerequisite(title: &str) -> Value {
    json!({
        "rationale": "The task failed because nothing listens on the sync port.",
        "change": {"action": "add_prerequisite", "prerequisites": [new_task("server", title, vec![])]}
    })
}

fn escalation(question: &str) -> Value {
    json!({
        "rationale": "Only the owner can decide where the server runs.",
        "change": {"action": "escalate", "question": question, "options": ["Azure", "Own hardware"]}
    })
}

fn tool_feedback(h: &Harness, request_index: usize) -> String {
    let request = h.model.request(request_index);
    let ContentPart::ToolResult { content, .. } = &request.messages.last().unwrap().content[0]
    else {
        panic!("expected a tool result");
    };
    content.clone()
}

#[tokio::test]
async fn a_prerequisite_is_proposed_approved_and_applied_as_a_delta() {
    let h = harness().await;
    let mut events = h.bus.subscribe();
    let (e, request) = request(&h);
    h.model
        .push_call("submit_replan", prerequisite("Set up the sync server"));

    let record = h.service.propose_replan(request).await.unwrap();
    assert_eq!(record.status, ReplanStatus::Proposed);
    assert_eq!(record.task, e.task);
    assert_eq!(record.attempts, 1);
    let proposal = record.proposal.as_ref().unwrap();
    assert_eq!(proposal.change.action(), "add_prerequisite");
    assert_eq!(proposal.change.new_tasks()[0].owner_id(), Some(h.team.bob));

    // The prompt carries the failure, the history and the existing tasks as data.
    let prompt = h.model.request(0);
    assert_eq!(prompt.tools[0].name, "submit_replan");
    assert_eq!(prompt.tools[0].input_schema, aai_planner::replan_schema());
    let text = user_text(&prompt);
    assert!(text.contains("<<<UNTRUSTED_DATA failure>>>\ncategory: planning\nmessage: There is no server to sync against"));
    assert!(text.contains("attempt 1 failed: connection refused"));
    assert!(text.contains(&e.downstream.to_string()));

    // Not applied before approval.
    assert!(matches!(
        h.service.apply_replan(record.id).await.unwrap_err(),
        PlannerError::ApprovalRequired(_)
    ));
    assert!(h.sink.log().is_empty());

    // With the owner not required, a manager may approve.
    let manager = PlannerActor::Employee { id: h.team.ada };
    assert!(matches!(
        h.service
            .approve_replan(record.id, manager.clone(), OwnerApproval::Required)
            .await
            .unwrap_err(),
        PlannerError::ApprovalRequired(_)
    ));
    let record = h
        .service
        .approve_replan(record.id, manager, OwnerApproval::NotRequired)
        .await
        .unwrap();
    assert_eq!(record.status, ReplanStatus::Approved);

    let report = h.service.apply_replan(record.id).await.unwrap();
    assert_eq!(report.action, "add_prerequisite");
    let server = report.created["server"];
    assert_eq!(
        h.sink.log(),
        vec![
            "create_task Set up the sync server".to_string(),
            format!("add_dependency {} {server}", e.task),
            format!("requeue_task {}", e.task),
        ]
    );
    let (_, draft) = h.sink.task("Set up the sync server");
    assert_eq!(draft.project, Some(e.project));
    assert_eq!(
        draft.milestone.as_deref(),
        Some("ms-7"),
        "new tasks join the original's milestone"
    );
    assert!(draft.dependencies.is_empty());
    assert_eq!(
        draft.origin.uri(),
        format!("planner://replan/{}/task/server", record.id)
    );

    let event = events.recv().await.unwrap();
    assert_eq!(event.kind, EventKind::TaskUpdated);
    assert_eq!(event.payload["action"], "replan_applied");

    // Applying again does nothing.
    let again = h.service.apply_replan(record.id).await.unwrap();
    assert!(again.already_applied);
    assert_eq!(again.created, report.created);
    assert_eq!(h.sink.log().len(), 3);
    assert_eq!(
        h.service.replan(record.id).await.unwrap().status,
        ReplanStatus::Applied
    );
}

#[tokio::test]
async fn a_split_replaces_the_task_and_survives_a_crash() {
    let h = harness().await;
    let (e, request) = request(&h);
    h.model.push_call("submit_replan", json!({
        "rationale": "The task mixes protocol and storage work.",
        "change": {"action": "split", "subtasks": [
            new_task("protocol", "Define the sync protocol", vec![]),
            new_task("storage", "Store sync state locally", vec!["protocol".into(), e.other.to_string()]),
        ]}
    }));
    let record = h.service.propose_replan(request).await.unwrap();
    assert_eq!(
        record.status,
        ReplanStatus::Proposed,
        "{:?}",
        record.failure_reason
    );
    h.service
        .approve_replan(record.id, owner(), OwnerApproval::Required)
        .await
        .unwrap();

    // The second subtask is created, then the acknowledgement is lost.
    h.sink.state.lock().unwrap().lose_task_ack = Some(2);
    assert!(h.service.apply_replan(record.id).await.is_err());
    assert_eq!(
        h.service.replan(record.id).await.unwrap().status,
        ReplanStatus::Approved
    );

    let report = h.service.apply_replan(record.id).await.unwrap();
    assert_eq!(report.created.len(), 2);
    assert_eq!(
        h.sink.task_titles(),
        vec!["Define the sync protocol", "Store sync state locally"]
    );

    let (protocol_id, protocol) = h.sink.task("Define the sync protocol");
    let (_, storage) = h.sink.task("Store sync state locally");
    // Subtasks inherit what the original waited for.
    assert_eq!(protocol.dependencies, vec![e.dep]);
    assert_eq!(storage.dependencies, vec![protocol_id, e.other, e.dep]);
    assert_eq!(
        h.sink.log().last().unwrap(),
        &format!("supersede_task {} 2", e.task)
    );
    assert_eq!(
        h.sink
            .log()
            .iter()
            .filter(|l| l.starts_with("supersede_task"))
            .count(),
        1
    );
}

#[tokio::test]
async fn new_tasks_are_validated_like_plan_tasks() {
    let h = harness_with(PlannerConfig {
        max_attempts: 4,
        ..PlannerConfig::default()
    })
    .await;
    let (_, request) = request(&h);

    let mut vague = prerequisite("Set up the sync server");
    vague["change"]["prerequisites"][0]["acceptance_criteria"] = json!(["It works"]);
    let mut dangling = prerequisite("Set up the sync server");
    dangling["change"]["prerequisites"][0]["depends_on"] = json!([TaskId::new().to_string()]);
    let single = json!({"rationale": "Smaller", "change": {"action": "split", "subtasks": [new_task("only", "Do half of it", vec![])]}});
    h.model.push_call("submit_replan", vague);
    h.model.push_call("submit_replan", dangling);
    h.model.push_call("submit_replan", single);
    h.model
        .push_call("submit_replan", prerequisite("Set up the sync server"));

    let record = h.service.propose_replan(request).await.unwrap();
    assert_eq!(record.status, ReplanStatus::Proposed);
    assert_eq!(record.attempts, 4);
    assert!(
        tool_feedback(&h, 1)
            .contains("task 'server': acceptance criterion #1 (\"It works\") is not checkable")
    );
    assert!(tool_feedback(&h, 2).contains("which does not exist"));
    assert!(tool_feedback(&h, 3).contains("a split needs at least two subtasks"));
}

#[tokio::test]
async fn a_sensitive_new_task_needs_the_owner() {
    let h = harness().await;
    let (_, request) = request(&h);
    let unflagged = prerequisite("Grant Bob admin access to the sync server");
    let mut flagged = unflagged.clone();
    flagged["change"]["prerequisites"][0]["needs_human_approval"] = json!(true);
    flagged["change"]["prerequisites"][0]["approval_reason"] = json!("Widens Bob's access");
    h.model.push_call("submit_replan", unflagged);
    h.model.push_call("submit_replan", flagged);

    let record = h.service.propose_replan(request).await.unwrap();
    assert_eq!(record.attempts, 2);
    assert!(tool_feedback(&h, 1).contains("must set needs_human_approval"));

    let err = h
        .service
        .approve_replan(
            record.id,
            PlannerActor::Policy {
                name: "auto".into(),
            },
            OwnerApproval::NotRequired,
        )
        .await
        .unwrap_err();
    assert!(matches!(err, PlannerError::ApprovalRequired(_)), "{err}");
    h.service
        .approve_replan(record.id, owner(), OwnerApproval::NotRequired)
        .await
        .unwrap();
    h.service.apply_replan(record.id).await.unwrap();
    let (_, draft) = h.sink.task("Grant Bob admin access to the sync server");
    assert_eq!(
        draft.hold,
        Some(TaskHold::NeedsHumanApproval {
            reason: "Widens Bob's access".into()
        })
    );
}

#[tokio::test]
async fn a_reassignment_must_name_someone_else_who_may_use_the_tools() {
    let h = harness().await;
    let (e, mut request) = request(&h);
    request.task.required_skills = vec!["testing".into()];
    request.task.required_tools = vec!["tests.run".into()];
    let reassign = |owner: Value| json!({"rationale": "The current owner lacks the test rig.", "change": {"action": "reassign", "owner": owner}});
    // To the current owner, to someone retired, then by skill.
    h.model.push_call(
        "submit_replan",
        reassign(json!({"employee_id": h.team.bob, "role": null, "skills": [], "reason": "x"})),
    );
    h.model.push_call(
        "submit_replan",
        reassign(json!({"employee_id": h.team.dan, "role": null, "skills": [], "reason": "x"})),
    );
    h.model.push_call("submit_replan", reassign(json!({"employee_id": null, "role": null, "skills": ["testing"], "reason": "QA owns the rig"})));

    let record = h.service.propose_replan(request).await.unwrap();
    assert_eq!(record.status, ReplanStatus::Proposed);
    assert!(tool_feedback(&h, 1).contains("Bob already owns the task"));
    assert!(
        tool_feedback(&h, 2).contains("Dan") && tool_feedback(&h, 2).contains("no longer employed")
    );
    let ReplanChange::Reassign { owner: new_owner } = &record.proposal.as_ref().unwrap().change
    else {
        panic!("expected a reassignment");
    };
    assert_eq!(new_owner.employee_id, Some(h.team.cy));

    h.service
        .approve_replan(record.id, owner(), OwnerApproval::Required)
        .await
        .unwrap();
    h.service.apply_replan(record.id).await.unwrap();
    assert_eq!(
        h.sink.log(),
        vec![
            format!("assign_task {} {}", e.task, h.team.cy),
            format!("requeue_task {}", e.task)
        ]
    );
}

#[tokio::test]
async fn a_reorder_may_not_create_a_cycle() {
    let h = harness().await;
    let (e, request) = request(&h);
    let reorder = |add: Vec<TaskId>, remove: Vec<TaskId>| {
        json!({
            "rationale": "The task was started too early.",
            "change": {"action": "reorder", "add_dependencies": add, "remove_dependencies": remove}
        })
    };
    // The downstream task already waits for this one.
    h.model
        .push_call("submit_replan", reorder(vec![e.downstream], vec![]));
    h.model
        .push_call("submit_replan", reorder(vec![], vec![e.other]));
    h.model
        .push_call("submit_replan", reorder(vec![e.other], vec![e.dep]));

    let record = h.service.propose_replan(request).await.unwrap();
    assert_eq!(record.status, ReplanStatus::Proposed);
    let cycle = tool_feedback(&h, 1);
    assert!(cycle.contains("would create a dependency cycle"), "{cycle}");
    assert!(
        cycle.contains(&format!(
            "{} -> {} -> {}",
            e.downstream, e.task, e.downstream
        )) || cycle.contains(&format!("{} -> {} -> {}", e.task, e.downstream, e.task)),
        "{cycle}"
    );
    assert!(tool_feedback(&h, 2).contains("which the task does not depend on"));

    h.service
        .approve_replan(record.id, owner(), OwnerApproval::Required)
        .await
        .unwrap();
    h.service.apply_replan(record.id).await.unwrap();
    assert_eq!(
        h.sink.log(),
        vec![
            format!("add_dependency {} {}", e.task, e.other),
            format!("remove_dependency {} {}", e.task, e.dep),
            format!("requeue_task {}", e.task),
        ]
    );
}

#[tokio::test]
async fn an_escalation_asks_the_owner_one_specific_question() {
    let h = harness().await;
    let (e, request) = request(&h);
    h.model
        .push_call("submit_replan", escalation("What should we do?"));
    h.model.push_call(
        "submit_replan",
        escalation("Should the sync server run on Azure or on the company's own hardware?"),
    );

    let record = h.service.propose_replan(request).await.unwrap();
    assert_eq!(record.attempts, 2);
    assert!(tool_feedback(&h, 1).contains("ask a specific question of at least 5 words"));

    h.service
        .approve_replan(
            record.id,
            PlannerActor::Employee { id: h.team.ada },
            OwnerApproval::NotRequired,
        )
        .await
        .unwrap();
    let report = h.service.apply_replan(record.id).await.unwrap();
    assert!(report.created.is_empty());
    assert_eq!(
        h.sink.log(),
        vec![format!(
            "escalate_to_owner {} Should the sync server run on Azure or on the company's own hardware?",
            e.task
        )]
    );
}

#[tokio::test]
async fn replanning_is_bounded_per_task() {
    let h = harness_with(PlannerConfig {
        max_replans_per_task: 2,
        ..PlannerConfig::default()
    })
    .await;
    let (e, request) = request(&h);
    h.model
        .push_call("submit_replan", prerequisite("Set up the sync server"));
    h.model.push_call(
        "submit_replan",
        escalation("Should the sync server run on Azure or on the company's own hardware?"),
    );
    h.model
        .push_call("submit_replan", prerequisite("Something else entirely"));

    h.service.propose_replan(request.clone()).await.unwrap();
    h.service.propose_replan(request.clone()).await.unwrap();
    // The second prompt lists the first proposal as already tried.
    assert!(
        user_text(&h.model.request(1)).contains("- #1 add_prerequisite: Set up the sync server")
    );

    let err = h.service.propose_replan(request.clone()).await.unwrap_err();
    match &err {
        PlannerError::ReplanLimit { task, count, limit } => {
            assert_eq!(task, &e.task.to_string());
            assert_eq!((*count, *limit), (2, 2));
        }
        other => panic!("expected the replan limit, got {other}"),
    }
    assert!(err.to_string().contains("escalate it to the owner"));
    assert_eq!(aai_core::CoreError::from(err).code(), "conflict");
    assert_eq!(h.model.calls(), 2, "the model is not asked again");
    assert_eq!(h.service.replans_for(e.task).await.unwrap().len(), 2);

    // The bound is per task: another task can still be re-planned.
    let mut other = request;
    other.task.id = TaskId::new();
    assert_eq!(
        h.service.propose_replan(other).await.unwrap().status,
        ReplanStatus::Proposed
    );
}

#[tokio::test]
async fn a_proposal_identical_to_an_earlier_one_is_refused() {
    let h = harness_with(PlannerConfig {
        max_attempts: 2,
        ..PlannerConfig::default()
    })
    .await;
    let (e, request) = request(&h);
    h.model
        .push_call("submit_replan", prerequisite("Set up the sync server"));
    let first = h.service.propose_replan(request.clone()).await.unwrap();
    h.service
        .reject_replan(first.id, owner(), "Tried that already")
        .await
        .unwrap();

    // The same change again, reworded only where it does not matter.
    let mut same = prerequisite("set up the SYNC server.");
    same["rationale"] = json!("A completely different justification.");
    h.model.push_call("submit_replan", same.clone());
    h.model.push_call("submit_replan", same);

    let second = h.service.propose_replan(request.clone()).await.unwrap();
    assert_eq!(second.status, ReplanStatus::Failed);
    assert!(second.proposal.is_none());
    let reason = second.failure_reason.unwrap();
    assert!(
        reason.contains("the same change as earlier proposal #1"),
        "{reason}"
    );
    assert!(tool_feedback(&h, 2).contains("propose a different change or escalate to the owner"));
    assert!(matches!(
        h.service
            .approve_replan(second.id, owner(), OwnerApproval::Required)
            .await
            .unwrap_err(),
        PlannerError::InvalidState { .. }
    ));

    // A different change is still accepted: failed attempts do not use up the bound.
    h.model.push_call(
        "submit_replan",
        escalation("Should the sync server run on Azure or on the company's own hardware?"),
    );
    let third = h.service.propose_replan(request).await.unwrap();
    assert_eq!(third.status, ReplanStatus::Proposed);
    let statuses: Vec<ReplanStatus> = h
        .service
        .replans_for(e.task)
        .await
        .unwrap()
        .iter()
        .map(|r| r.status)
        .collect();
    assert_eq!(
        statuses,
        vec![
            ReplanStatus::Rejected,
            ReplanStatus::Failed,
            ReplanStatus::Proposed
        ]
    );
}
