//! Scenario 1: template company -> hire -> task with acceptance criteria ->
//! work with a scripted model -> a held tool call approved by the owner ->
//! the run finishes -> each criterion reviewed with evidence -> completed.

use crate::support::*;
use aai_app::{AppCore, CriterionVerdict};
use aai_core::EventKind;
use aai_gateway::MockStep;
use aai_org::{TemplateOptions, templates};
use aai_runtime::AgentStatus;
use aai_tasks::TaskStatus;
use aai_tools::{ApprovalStatus, AuditDecision, ToolStatus};
use serde_json::json;

#[tokio::test]
async fn template_company_task_runs_through_approval_and_review_to_completion() {
    let dir = tempfile::tempdir().unwrap();
    let core = AppCore::open_in_memory_at(dir.path()).await.unwrap();
    let (_, mock) = add_mock(&core, "Main", 1, &["m"]).await;
    let owner = owner_session(&core).await;
    let log = EventLog::start(&core.bus);

    // Company from a template, then a hire of our own.
    let studio = core
        .org
        .create_company_from_template(templates::SOFTWARE_STUDIO, TemplateOptions::default())
        .await
        .unwrap();
    let company = studio.company.id;
    assert!(
        !studio.employees.is_empty(),
        "the template staffs the company"
    );
    let ada = hire(&core, company, "Ada", &["fs.read", "fs.write"]).await;

    // A task with acceptance criteria.
    let criteria = ["The stale file is gone", "Nothing else was touched"];
    let task = ready_task(&core, company, "Remove the stale file", ada, &criteria).await;
    let workspace = dir.path().join(company.to_string());
    std::fs::create_dir_all(&workspace).unwrap();
    std::fs::write(workspace.join("old.txt"), "stale").unwrap();
    std::fs::write(workspace.join("keep.txt"), "keep").unwrap();

    // The model deletes the file (a held action), then reports.
    mock.push(call("fs_delete", json!({"path": "old.txt"})))
        .push(MockStep::Text("Removed old.txt.".into()));
    core.start_task_work(task).await.unwrap();
    assert!(core.wait_for_idle(WAIT).await);

    // Held: nothing ran, the run waits for the owner.
    assert!(
        workspace.join("old.txt").exists(),
        "a held action has not run"
    );
    assert_eq!(
        core.tasks.get_task(task).await.unwrap().status,
        TaskStatus::Waiting
    );
    let pending = core.approvals_pending(Some(company)).await.unwrap();
    assert_eq!(pending.len(), 1, "{pending:?}");
    let request = pending[0].request.clone();
    assert_eq!(request.tool, "fs.delete");
    assert_eq!(request.employee_id, ada);

    // A human decides.
    let outcome = core
        .approve_tool_call(&owner, request.id, Some("yes, it is stale".into()))
        .await
        .unwrap();
    assert_eq!(outcome.request.status, ApprovalStatus::Executed);
    assert_eq!(outcome.result.as_ref().unwrap().status, ToolStatus::Success);
    assert!(
        outcome
            .request
            .decided_by
            .as_deref()
            .unwrap()
            .starts_with("user:"),
        "{:?}",
        outcome.request.decided_by
    );
    assert!(outcome.resumed, "{:?}", outcome.not_resumed_reason);
    assert!(core.wait_for_idle(WAIT).await);
    assert!(
        !workspace.join("old.txt").exists(),
        "the approved action ran"
    );
    assert!(workspace.join("keep.txt").exists());

    // The run finished; the employee saying "done" is not verification.
    let view = core.task_view(task).await.unwrap();
    assert_eq!(view.runs.len(), 1);
    assert_eq!(view.runs[0].status, AgentStatus::Completed);
    assert_eq!(view.detail.task.status, TaskStatus::Reviewing);
    assert_eq!(view.detail.unverified_criteria.len(), 2);
    let deletes: Vec<_> = view
        .tool_calls
        .iter()
        .filter(|a| a.tool == "fs.delete" && a.decision == AuditDecision::Approved)
        .collect();
    assert_eq!(deletes.len(), 1, "the approved call ran exactly once");

    // Each criterion reviewed with evidence.
    let done = core
        .review_complete(
            &owner,
            task,
            vec![
                CriterionVerdict {
                    index: 0,
                    note: Some("old.txt no longer exists in the workspace".into()),
                },
                CriterionVerdict {
                    index: 1,
                    note: Some("keep.txt is untouched".into()),
                },
            ],
        )
        .await
        .unwrap();
    assert_eq!(done.status, TaskStatus::Completed);
    let view = core.task_view(task).await.unwrap();
    assert!(view.detail.verified);
    let result = view.detail.task.result.clone().unwrap();
    assert_eq!(result.summary, "Removed old.txt.");
    assert_eq!(result.evidence.len(), 2);

    // The audit trail is intact.
    let report = core.security.audit().verify_chain().await.unwrap();
    assert!(report.ok, "{report:?}");

    // The events were emitted in order.
    let events = log.snapshot().await;
    let kinds: Vec<EventKind> = events.iter().map(|e| e.kind).collect();
    let first = |pred: &dyn Fn(&aai_core::Event) -> bool, what: &str| -> usize {
        events
            .iter()
            .position(pred)
            .unwrap_or_else(|| panic!("no {what} event in {kinds:?}"))
    };
    let last = |pred: &dyn Fn(&aai_core::Event) -> bool, what: &str| -> usize {
        events
            .iter()
            .rposition(pred)
            .unwrap_or_else(|| panic!("no {what} event in {kinds:?}"))
    };
    let created = first(&|e| e.kind == EventKind::CompanyCreated, "company created");
    let hired = first(&|e| e.kind == EventKind::EmployeeHired, "employee hired");
    let task_created = first(&|e| e.kind == EventKind::TaskCreated, "task created");
    let assigned = first(&|e| e.kind == EventKind::TaskAssigned, "task assigned");
    let started = first(&|e| e.kind == EventKind::AgentStarted, "agent started");
    let approved = first(
        &|e| e.payload["change"] == "approval_approved",
        "approval decided",
    );
    let completed = first(&|e| e.kind == EventKind::AgentCompleted, "agent completed");
    let final_status = last(
        &|e| e.kind == EventKind::TaskStatusChanged,
        "task status changed",
    );
    let order = [
        ("company created", created),
        ("employee hired", hired),
        ("task created", task_created),
        ("task assigned", assigned),
        ("agent started", started),
        ("approval decided", approved),
        ("agent completed", completed),
        ("final status change", final_status),
    ];
    for pair in order.windows(2) {
        assert!(
            pair[0].1 < pair[1].1,
            "{} (#{}) should come before {} (#{}): {kinds:?}",
            pair[0].0,
            pair[0].1,
            pair[1].0,
            pair[1].1
        );
    }
    assert!(core.work_running().is_empty());
}
