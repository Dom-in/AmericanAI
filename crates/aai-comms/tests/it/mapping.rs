use aai_comms::{NewNotification, NotificationKind, Severity, notification_for_event};
use aai_core::id::{AccountId, CompanyId, EmployeeId, ProjectId, TaskId};
use aai_core::{Event, EventKind};
use serde_json::{Value, json};

fn map(kind: EventKind, summary: &str, payload: Value) -> Option<NewNotification> {
    notification_for_event(&Event::new(kind, summary, payload))
}

fn must(kind: EventKind, summary: &str, payload: Value) -> NewNotification {
    map(kind, summary, payload).unwrap_or_else(|| panic!("{kind:?} should notify"))
}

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
fn resumption_and_recovery() {
    let employee = EmployeeId::new();
    for kind in [EventKind::AgentResumed, EventKind::AgentRecovered] {
        let n = must(
            kind,
            "Ada picked the task back up",
            json!({"employee_id": employee, "agent_name": "Ada"}),
        );
        assert_eq!(
            (n.kind, n.severity),
            (NotificationKind::AgentResumed, Severity::Info)
        );
        assert_eq!(n.title, "Agent resumed: Ada");
        assert_eq!(n.body, "Ada picked the task back up");
        assert_eq!(n.entities.employee, Some(employee));
    }
}

#[test]
fn account_health() {
    let account = AccountId::new();
    // The payload shape the gateway publishes.
    let quota = must(
        EventKind::AccountHealthChanged,
        "account \"main\" is now unavailable",
        json!({"account_id": account, "status": "unavailable", "error_kind": "quota_exhausted", "unavailable_until": "2026-03-10T13:00:00Z"}),
    );
    assert_eq!(
        (quota.kind, quota.severity),
        (NotificationKind::UsageLimitReached, Severity::Warning)
    );
    assert_eq!(quota.title, "Usage limit reached");
    assert_eq!(quota.body, "account \"main\" is now unavailable");
    assert_eq!(quota.entities.account, Some(account));
    assert_eq!(quota.dedupe_key, Some(format!("account_limit:{account}")));

    let auth = must(
        EventKind::AccountHealthChanged,
        "account \"main\" is now unavailable",
        json!({"account_id": account, "status": "unavailable", "error_kind": "auth"}),
    );
    assert_eq!(
        (auth.kind, auth.severity, auth.title.as_str()),
        (
            NotificationKind::CriticalIssue,
            Severity::Warning,
            "Account unavailable"
        )
    );

    let limited = must(
        EventKind::AccountHealthChanged,
        "",
        json!({"account_id": account, "status": "degraded", "error_kind": "rate_limited", "account_name": "main"}),
    );
    assert_eq!(
        (limited.kind, limited.severity),
        (NotificationKind::UsageLimitReached, Severity::Info)
    );
    assert_eq!(limited.title, "Account rate limited: main");
    assert_eq!(
        limited.body, "rate_limited",
        "falls back to the error kind when the event has no summary"
    );
    // A flapping account maps to one key however often it flaps.
    assert_eq!(limited.dedupe_key, quota.dedupe_key);

    for payload in [
        json!({"account_id": account, "status": "healthy"}),
        json!({"account_id": account, "status": "unknown"}),
        json!({"account_id": account, "status": "degraded", "error_kind": "server"}),
        json!({"account_id": account}),
    ] {
        assert!(
            map(EventKind::AccountHealthChanged, "x", payload.clone()).is_none(),
            "{payload}"
        );
    }
}

#[test]
fn project_completion_is_a_milestone() {
    let project = ProjectId::new();
    let company = CompanyId::new();
    let n = must(
        EventKind::ProjectUpdated,
        "Project Apollo completed",
        json!({"project_id": project, "company_id": company, "status": "completed", "name": "Apollo"}),
    );
    assert_eq!(
        (n.kind, n.severity, n.title.as_str()),
        (
            NotificationKind::MilestoneReached,
            Severity::Success,
            "Project completed: Apollo"
        )
    );
    assert_eq!(
        (n.entities.project, n.entities.company),
        (Some(project), Some(company))
    );
    assert!(
        map(
            EventKind::ProjectUpdated,
            "renamed",
            json!({"project_id": project, "name": "Apollo 2"})
        )
        .is_none()
    );
    assert!(
        map(
            EventKind::ProjectUpdated,
            "paused",
            json!({"project_id": project, "status": "paused"})
        )
        .is_none()
    );
}

#[test]
fn emergency_and_organisation_events() {
    let stop = must(
        EventKind::EmergencyStop,
        "Emergency stop engaged by the owner",
        Value::Null,
    );
    assert_eq!(
        (stop.kind, stop.severity, stop.title.as_str()),
        (
            NotificationKind::CriticalIssue,
            Severity::Critical,
            "Emergency stop activated"
        )
    );
    assert_eq!(stop.body, "Emergency stop engaged by the owner");

    let resume = must(EventKind::EmergencyResume, "Resumed", Value::Null);
    assert_eq!(
        (resume.kind, resume.severity),
        (NotificationKind::SystemNotice, Severity::Info)
    );

    let employee = EmployeeId::new();
    let reassigned = must(
        EventKind::ManagerReassigned,
        "Grace now reports to Ada",
        json!({"employee_id": employee, "employee_name": "Grace"}),
    );
    assert_eq!(
        (
            reassigned.kind,
            reassigned.title.as_str(),
            reassigned.body.as_str()
        ),
        (
            NotificationKind::SystemNotice,
            "Manager reassigned: Grace",
            "Grace now reports to Ada"
        )
    );
}

#[test]
fn routine_events_do_not_notify() {
    let quiet = [
        EventKind::CompanyCreated,
        EventKind::CompanyUpdated,
        EventKind::CompanyDeleted,
        EventKind::DepartmentCreated,
        EventKind::DepartmentDeleted,
        EventKind::EmployeeHired,
        EventKind::EmployeeUpdated,
        EventKind::EmployeeStatusChanged,
        EventKind::EmployeeRetired,
        EventKind::ProjectCreated,
        EventKind::TaskCreated,
        EventKind::TaskAssigned,
        EventKind::AccountConnected,
        EventKind::AccountUpdated,
        EventKind::AccountRemoved,
        EventKind::ModelsDiscovered,
        EventKind::ModelRequestCompleted,
        EventKind::SettingsChanged,
        EventKind::AgentStarted,
        EventKind::AgentStatusChanged,
        EventKind::AgentPaused,
    ];
    for kind in quiet {
        assert!(
            map(
                kind,
                "something routine",
                json!({"status": "completed", "task_id": TaskId::new()})
            )
            .is_none(),
            "{kind:?}"
        );
    }
}

/// Every kind this mapping notifies for, used to check payload tolerance.
const NOTIFYING: [EventKind; 14] = [
    EventKind::TaskStatusChanged,
    EventKind::AgentCompleted,
    EventKind::AgentFailed,
    EventKind::AgentBlocked,
    EventKind::AgentRequestedHelp,
    EventKind::AgentHandover,
    EventKind::AgentModelSwitched,
    EventKind::ModelFallback,
    EventKind::AgentResumed,
    EventKind::AgentRecovered,
    EventKind::AccountHealthChanged,
    EventKind::ProjectUpdated,
    EventKind::EmergencyStop,
    EventKind::ManagerReassigned,
];

#[test]
fn malformed_payloads_never_panic_and_still_read_sensibly() {
    let payloads = [
        Value::Null,
        json!({}),
        json!([]),
        json!([1, 2, 3]),
        json!("just a string"),
        json!(42),
        json!(true),
        json!({"task_id": 17, "employee_id": null, "account_id": ["x"], "project_id": {"nested": true}}),
        json!({"task_id": "not-a-uuid", "employee_id": "", "status": 5, "error": {"code": 1}}),
        json!({"status": "", "to": "   ", "title": "", "employee_name": "  ", "reason": ""}),
        json!({"status": "COMPLETED", "error_kind": 12, "from_model": null, "to_model": 7}),
        json!({"status": "unavailable", "error_kind": null}),
        json!({"approval_required": "yes", "needs_approval": 1}),
        json!({"title": "x".repeat(10_000), "reason": "y".repeat(100_000)}),
    ];
    for kind in NOTIFYING {
        for payload in &payloads {
            for summary in ["", "   ", "A summary"] {
                if let Some(n) = map(kind, summary, payload.clone()) {
                    assert!(
                        !n.title.trim().is_empty(),
                        "{kind:?} with {payload} produced an empty title"
                    );
                    assert_eq!(
                        n.entities.task, None,
                        "{kind:?}: malformed ids are ignored, not guessed"
                    );
                    assert_eq!(n.entities.employee, None);
                }
            }
        }
    }

    // With no payload at all, kinds that do not depend on a status still notify with a generic title.
    let generic: Vec<(EventKind, &str)> = vec![
        (EventKind::AgentCompleted, "Task completed"),
        (EventKind::AgentFailed, "Agent failed"),
        (EventKind::AgentBlocked, "Agent blocked"),
        (EventKind::AgentRequestedHelp, "An agent asked for help"),
        (EventKind::AgentHandover, "Agent switched model"),
        (EventKind::AgentModelSwitched, "Agent switched model"),
        (EventKind::ModelFallback, "Agent switched model"),
        (EventKind::AgentResumed, "Agent resumed"),
        (EventKind::AgentRecovered, "Agent resumed"),
        (EventKind::EmergencyStop, "Emergency stop activated"),
        (EventKind::ManagerReassigned, "Manager reassigned"),
    ];
    for (kind, title) in generic {
        let n = must(kind, "", Value::Null);
        assert_eq!(n.title, title, "{kind:?}");
        assert_eq!(n.entities, Default::default());
    }
}
