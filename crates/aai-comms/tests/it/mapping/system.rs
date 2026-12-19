//! Recovery, account health, milestones, emergencies, routine events and
//! malformed payloads.

use super::*;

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
