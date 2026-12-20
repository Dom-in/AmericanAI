//! Task, agent, handover, help and model-switch events.

use super::*;

#[test]
fn task_status_changes() {
    let task = TaskId::new();
    let project = ProjectId::new();
    let n = must(
        EventKind::TaskStatusChanged,
        "Task \"Ship installer\" moved to completed",
        json!({"task_id": task, "project_id": project, "status": "completed", "title": "Ship installer"}),
    );
    assert_eq!(
        (n.kind, n.severity),
        (NotificationKind::TaskCompleted, Severity::Success)
    );
    assert_eq!(n.title, "Task completed: Ship installer");
    assert_eq!(n.body, "Task \"Ship installer\" moved to completed");
    assert_eq!(
        (n.entities.task, n.entities.project),
        (Some(task), Some(project))
    );
    assert_eq!(n.dedupe_key, Some(format!("task_completed:{task}")));

    let n = must(
        EventKind::TaskStatusChanged,
        "failed",
        json!({"task_id": task, "to": "Failed", "error": "tests do not compile"}),
    );
    assert_eq!(
        (n.kind, n.severity, n.title.as_str(), n.body.as_str()),
        (
            NotificationKind::AgentFailed,
            Severity::Warning,
            "Task failed",
            "tests do not compile"
        )
    );

    let n = must(
        EventKind::TaskStatusChanged,
        "Task blocked by a failed dependency",
        json!({"task_id": task, "new_status": "blocked"}),
    );
    assert_eq!(
        (n.kind, n.severity, n.title.as_str()),
        (
            NotificationKind::AgentBlocked,
            Severity::Warning,
            "Task blocked"
        )
    );
    assert_eq!(n.body, "Task blocked by a failed dependency");

    // Routine transitions and unreadable payloads are not news.
    for status in ["in_progress", "assigned", "reviewing", "ready", "cancelled"] {
        assert!(
            map(
                EventKind::TaskStatusChanged,
                "moved",
                json!({"task_id": task, "status": status})
            )
            .is_none(),
            "{status}"
        );
    }
    assert!(
        map(
            EventKind::TaskStatusChanged,
            "moved",
            json!({"task_id": task})
        )
        .is_none()
    );
    assert!(map(EventKind::TaskStatusChanged, "moved", Value::Null).is_none());
}

#[test]
fn agent_completed_collapses_with_the_task_event() {
    let task = TaskId::new();
    let employee = EmployeeId::new();
    let from_agent = must(
        EventKind::AgentCompleted,
        "Ada finished the run",
        json!({"task_id": task, "employee_id": employee, "task_title": "Ship installer"}),
    );
    let from_task = must(
        EventKind::TaskStatusChanged,
        "done",
        json!({"task_id": task, "status": "completed"}),
    );
    assert_eq!(
        (from_agent.kind, from_agent.severity),
        (NotificationKind::TaskCompleted, Severity::Success)
    );
    assert_eq!(from_agent.title, "Task completed: Ship installer");
    assert_eq!(from_agent.entities.employee, Some(employee));
    assert_eq!(
        from_agent.dedupe_key, from_task.dedupe_key,
        "both describe the same completion"
    );

    let bare = must(EventKind::AgentCompleted, "", Value::Null);
    assert_eq!(bare.title, "Task completed");
    assert_eq!(bare.dedupe_key, None);
}

#[test]
fn agent_failed_and_blocked() {
    let employee = EmployeeId::new();
    let task = TaskId::new();
    let n = must(
        EventKind::AgentFailed,
        "Run failed",
        json!({"employee_id": employee, "task_id": task, "employee_name": "Ada", "error": "provider returned 500 three times", "run_id": "run-9"}),
    );
    assert_eq!(
        (n.kind, n.severity),
        (NotificationKind::AgentFailed, Severity::Warning)
    );
    assert_eq!(n.title, "Agent failed: Ada");
    assert_eq!(n.body, "provider returned 500 three times");
    assert_eq!(
        (n.entities.employee, n.entities.task),
        (Some(employee), Some(task))
    );
    assert_eq!(n.dedupe_key.as_deref(), Some("agent_failed:run-9"));

    let n = must(
        EventKind::AgentBlocked,
        "Ada is blocked",
        json!({"employee_id": employee, "reason": "missing credentials"}),
    );
    assert_eq!(
        (n.kind, n.severity, n.title.as_str(), n.body.as_str()),
        (
            NotificationKind::AgentBlocked,
            Severity::Warning,
            "Agent blocked",
            "missing credentials"
        )
    );
    assert_eq!(n.dedupe_key, Some(format!("agent_blocked:{employee}")));

    // A block that waits on the user is an approval request.
    for payload in [
        json!({"employee_id": employee, "approval_required": true, "reason": "wants to delete the staging database"}),
        json!({"employee_id": employee, "blocked_on": "approval"}),
        json!({"employee_id": employee, "status": "waiting_for_approval"}),
        // Exactly what aai-tools publishes when it holds a call.
        json!({"reason": "tool_approval_required", "approval_id": "0193f0c2-0000-7000-8000-000000000000", "tool": "fs.delete", "risk": "high", "employee_id": employee}),
    ] {
        let n = must(EventKind::AgentBlocked, "Ada needs approval", payload);
        assert_eq!(
            (n.kind, n.severity),
            (NotificationKind::ApprovalNeeded, Severity::Warning)
        );
        assert!(n.title.starts_with("Approval needed"));
    }
}

#[test]
fn a_held_tool_call_reads_as_a_sentence() {
    let employee = EmployeeId::new();
    // Exactly what aai-tools publishes, plus the name the notification service adds.
    let n = must(
        EventKind::AgentBlocked,
        "Approval needed: delete reports/q3.xlsx",
        json!({"reason": "tool_approval_required", "approval_id": "0193f0c2-0000-7000-8000-000000000000",
               "tool": "fs.delete", "risk": "high", "employee_id": employee, "employee_name": "Ada"}),
    );
    assert_eq!(n.kind, NotificationKind::ApprovalNeeded);
    assert_eq!(n.title, "Approval needed: Ada");
    assert_eq!(
        n.body,
        "Ada asked to use fs.delete (high risk): delete reports/q3.xlsx. Nothing runs until you approve it."
    );
    assert!(!n.body.contains("tool_approval_required"));

    // Without a name or a summary it still says what is asked.
    let n = must(
        EventKind::AgentBlocked,
        "",
        json!({"reason": "tool_approval_required", "tool": "shell.run", "risk": "medium"}),
    );
    assert_eq!(
        n.body,
        "An AI employee asked to use shell.run (medium risk). Nothing runs until you approve it."
    );

    // A free-text approval reason (no tool) is shown as written.
    let n = must(
        EventKind::AgentBlocked,
        "Ada is blocked",
        json!({"approval_required": true, "reason": "wants to delete the staging database"}),
    );
    assert_eq!(n.body, "wants to delete the staging database");
}

#[test]
fn handovers_are_titled_by_their_reason() {
    let employee = EmployeeId::new();
    // As aai-runtime publishes it: the reason is a tagged object.
    let runtime = |reason: Value| {
        json!({"reason": reason, "from_model": {"account_id": AccountId::new(), "model_id": "alpha", "provider": "A", "context_window": null},
               "model": null, "run_id": "run-7", "employee_id": employee, "employee_name": "Ada"})
    };

    let paused = must(
        EventKind::AgentHandover,
        "Ada created a handover report (the run was paused)",
        runtime(json!({"type": "paused"})),
    );
    assert_eq!(paused.title, "Ada paused; progress saved");
    assert_eq!(paused.kind, NotificationKind::SystemNotice);
    assert!(!paused.title.contains("switched model"));
    assert_eq!(
        paused.body,
        "Ada created a handover report (the run was paused)"
    );
    assert_eq!(paused.dedupe_key.as_deref(), Some("agent_handover:run-7"));

    let interrupted = must(
        EventKind::AgentHandover,
        "x",
        runtime(json!({"type": "interrupted"})),
    );
    assert_eq!(interrupted.title, "Ada was interrupted; progress saved");
    assert_eq!(interrupted.kind, NotificationKind::SystemNotice);

    let reassigned = must(
        EventKind::AgentHandover,
        "x",
        runtime(json!({"type": "reassigned", "detail": "moved to Bob"})),
    );
    assert_eq!(reassigned.title, "Ada's work was handed over");
    assert_eq!(reassigned.body, "moved to Bob");

    // A handover because the model failed is the start of a model switch.
    let limit = must(
        EventKind::AgentHandover,
        "x",
        runtime(json!({"type": "usage_limit", "detail": "quota exhausted"})),
    );
    assert_eq!(limit.title, "Ada switching model: usage limit reached");
    assert_eq!(limit.kind, NotificationKind::AgentSwitchedProvider);
    assert_eq!(limit.body, "quota exhausted");
    assert_eq!(limit.dedupe_key.as_deref(), Some("agent_switch:run-7"));
    let down = must(
        EventKind::AgentHandover,
        "x",
        json!({"reason": {"type": "provider_unavailable", "detail": "503"}}),
    );
    assert_eq!(down.title, "Agent switching model: provider unavailable");
    let unfit = must(
        EventKind::AgentHandover,
        "x",
        json!({"reason": "model_incompatible"}),
    );
    assert_eq!(
        unfit.title,
        "Agent switching model: the model could not handle the request"
    );
}

#[test]
fn requests_for_help() {
    let employee = EmployeeId::new();
    let to_owner = must(
        EventKind::AgentRequestedHelp,
        "Escalation to the owner",
        json!({"employee_id": employee, "to": "owner", "reason": "out of budget", "message_id": "m-1"}),
    );
    assert_eq!(
        (to_owner.kind, to_owner.severity),
        (NotificationKind::AgentBlocked, Severity::Warning)
    );
    assert_eq!(to_owner.title, "An agent escalated to you");
    assert_eq!(to_owner.body, "out of budget");
    assert_eq!(to_owner.dedupe_key.as_deref(), Some("agent_help:m-1"));

    let to_manager = must(
        EventKind::AgentRequestedHelp,
        "Escalation to a manager",
        json!({"employee_id": employee, "to": format!("employee:{}", EmployeeId::new())}),
    );
    assert_eq!(to_manager.severity, Severity::Info);
    assert_eq!(to_manager.title, "An agent asked for help");
}

#[test]
fn model_and_provider_switches() {
    let employee = EmployeeId::new();
    let switched = must(
        EventKind::AgentModelSwitched,
        "Ada moved to another model",
        json!({"employee_id": employee, "from_model": "alpha-large", "to_model": "beta-medium", "reason": "usage limit reached", "run_id": "run-3"}),
    );
    assert_eq!(
        (switched.kind, switched.severity),
        (NotificationKind::AgentSwitchedProvider, Severity::Info)
    );
    assert_eq!(
        switched.title,
        "Agent switched model: alpha-large -> beta-medium"
    );
    assert_eq!(switched.body, "usage limit reached");

    // The handover report for the same run is the same occurrence.
    let handover = must(
        EventKind::AgentHandover,
        "Handover report saved",
        json!({"employee_id": employee, "run_id": "run-3"}),
    );
    assert_eq!(handover.kind, NotificationKind::AgentSwitchedProvider);
    assert_eq!(handover.title, "Agent switched model");
    assert_eq!(handover.dedupe_key, switched.dedupe_key);

    let fallback = must(
        EventKind::ModelFallback,
        "Fell back",
        json!({"model": "gamma-small"}),
    );
    assert_eq!(
        (
            fallback.kind,
            fallback.title.as_str(),
            fallback.body.as_str()
        ),
        (
            NotificationKind::AgentSwitchedProvider,
            "Agent switched to gamma-small",
            "Fell back"
        )
    );
}

#[test]
fn a_held_automation_asks_the_owner() {
    let held = must(
        EventKind::WorkflowNeedsApproval,
        "Workflow \"Weekly post\" is waiting for a decision",
        json!({"workflow_run_id": "run-9", "step_id": "ask", "workflow_name": "Weekly post", "prompt": "Publish it?"}),
    );
    assert_eq!(
        (held.kind, held.severity),
        (NotificationKind::ApprovalNeeded, Severity::Warning)
    );
    assert_eq!(held.title, "Automation needs your answer: Weekly post");
    assert_eq!(held.body, "Publish it?");
    assert_eq!(
        held.dedupe_key.as_deref(),
        Some("automation_approval:run-9:ask")
    );
    let again = must(
        EventKind::WorkflowNeedsApproval,
        "",
        json!({"workflow_run_id": "run-9", "step_id": "ask", "workflow_name": "Weekly post", "prompt": "Publish it?", "reminders": 2}),
    );
    assert_eq!(
        again.title,
        "Automation still waiting for your answer: Weekly post"
    );
    assert_eq!(
        again.dedupe_key.as_deref(),
        Some("automation_approval:run-9:ask:2")
    );
}
