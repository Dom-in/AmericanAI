//! Translating bus events into owner notifications.
//!
//! Event payloads are free-form JSON written by other subsystems, so this
//! module reads them defensively: every field is optional, several spellings
//! are accepted for the common ones, and a missing field degrades the wording
//! of the notification, never the fact that one is produced.

use super::model::{EntityRefs, NewNotification, NotificationKind, Severity};
use aai_core::{Event, EventKind};
use serde_json::Value;
use std::str::FromStr;

mod payload;

use payload::{HandoverReason, Payload};

/// The task is a reply to the owner (aai-app `CHAT_REPLY_KIND`): its answer
/// arrives as an unread message, so its completion is not announced again.
fn answers_in_chat(p: &Payload<'_>) -> bool {
    p.text(&["task_kind"]).as_deref() == Some("chat_reply")
}

/// The notification a bus event should raise, if the user would care about it.
///
/// Pure and total: it never panics, whatever the payload looks like.
///
/// | Event | Notification |
/// |---|---|
/// | `TaskStatusChanged` to completed / failed / blocked | `TaskCompleted` / `AgentFailed` / `AgentBlocked` |
/// | `AgentCompleted` | `TaskCompleted` (collapses with the task event for the same task) |
/// | `AgentFailed` | `AgentFailed` |
/// | `AgentBlocked` | `ApprovalNeeded` if the payload says approval is awaited, else `AgentBlocked` |
/// | `AgentRequestedHelp` | `AgentBlocked` (warning when addressed to the owner) |
/// | `AgentHandover` because the run paused, was interrupted or reassigned | `SystemNotice` |
/// | `AgentHandover` for a model switch, `AgentModelSwitched`, `ModelFallback` | `AgentSwitchedProvider` |
/// | `AgentResumed`, `AgentRecovered` | `AgentResumed` |
/// | `AccountHealthChanged` to unavailable, or degraded by a rate limit | `UsageLimitReached` or `CriticalIssue` |
/// | `ProjectUpdated` to completed | `MilestoneReached` |
/// | `EmergencyStop` / `EmergencyResume` | `CriticalIssue` / `SystemNotice` |
/// | `DeviceStopIncomplete` | `CriticalIssue` |
/// | `ManagerReassigned` | `SystemNotice` |
/// | `OrdersInContent` | `SystemNotice` (quiet, once per run and tool) |
/// | `WorkflowNeedsApproval` | `ApprovalNeeded` |
///
/// Everything else (creation, routine updates, per-request telemetry) is
/// activity-feed material and yields `None`.
pub fn notification_for_event(event: &Event) -> Option<NewNotification> {
    let p = Payload(&event.payload);
    let entities = p.entities();
    let summary = event.summary.trim();
    let make =
        |kind: NotificationKind, severity: Severity, title: String, body: String| NewNotification {
            kind,
            severity,
            title,
            body,
            entities,
            dedupe_key: None,
        };
    // "Task completed: Ship the installer" when a name is known, "Task completed" otherwise.
    let titled = |base: &str, name: Option<String>| match name {
        Some(n) => format!("{base}: {n}"),
        None => base.to_string(),
    };
    // Prefer a specific explanation from the payload, fall back to the event's own one-liner.
    let detail = || {
        p.text(&["error", "reason", "message", "detail"])
            .unwrap_or_else(|| summary.to_string())
    };
    let keyed = |n: NewNotification, prefix: &str, id: Option<String>| match id {
        Some(id) => n.dedupe_key(format!("{prefix}:{id}")),
        None => n,
    };
    let task_key = entities.task.map(|t| t.to_string());
    let employee_key = entities.employee.map(|e| e.to_string());
    let agent_key = || {
        p.text(&["run_id"])
            .or_else(|| employee_key.clone())
            .or_else(|| task_key.clone())
    };

    Some(match event.kind {
        EventKind::TaskStatusChanged => {
            let status = p
                .text(&["status", "to", "new_status", "to_status"])?
                .to_ascii_lowercase();
            let name = p.task_name();
            match status.as_str() {
                "completed" | "complete" | "done" if answers_in_chat(&p) => return None,
                "completed" | "complete" | "done" => keyed(
                    make(
                        NotificationKind::TaskCompleted,
                        Severity::Success,
                        titled("Task completed", name),
                        summary.to_string(),
                    ),
                    "task_completed",
                    task_key.clone(),
                ),
                "failed" => keyed(
                    make(
                        NotificationKind::AgentFailed,
                        Severity::Warning,
                        titled("Task failed", name),
                        detail(),
                    ),
                    "task_failed",
                    task_key.clone(),
                ),
                "blocked" => keyed(
                    make(
                        NotificationKind::AgentBlocked,
                        Severity::Warning,
                        titled("Task blocked", name),
                        detail(),
                    ),
                    "task_blocked",
                    task_key.clone(),
                ),
                _ => return None,
            }
        }
        EventKind::AgentCompleted if answers_in_chat(&p) => return None,
        EventKind::AgentCompleted => {
            let n = make(
                NotificationKind::TaskCompleted,
                Severity::Success,
                titled("Task completed", p.task_name()),
                summary.to_string(),
            );
            match task_key.clone() {
                Some(task) => n.dedupe_key(format!("task_completed:{task}")),
                None => keyed(n, "agent_completed", agent_key()),
            }
        }
        EventKind::AgentFailed => keyed(
            make(
                NotificationKind::AgentFailed,
                Severity::Warning,
                titled("Agent failed", p.employee_name()),
                detail(),
            ),
            "agent_failed",
            agent_key(),
        ),
        EventKind::AgentBlocked => {
            if p.awaits_approval() {
                keyed(
                    make(
                        NotificationKind::ApprovalNeeded,
                        Severity::Warning,
                        titled("Approval needed", p.employee_name()),
                        p.approval_body(summary).unwrap_or_else(detail),
                    ),
                    "approval_needed",
                    agent_key(),
                )
            } else {
                keyed(
                    make(
                        NotificationKind::AgentBlocked,
                        Severity::Warning,
                        titled("Agent blocked", p.employee_name()),
                        detail(),
                    ),
                    "agent_blocked",
                    agent_key(),
                )
            }
        }
        EventKind::AgentRequestedHelp => {
            let to_owner = p
                .text(&["to", "recipient"])
                .is_some_and(|t| t.eq_ignore_ascii_case("owner"));
            let (severity, title) = if to_owner {
                (Severity::Warning, "An agent escalated to you")
            } else {
                (Severity::Info, "An agent asked for help")
            };
            // Escalations carry a message id, so distinct escalations stay distinct.
            keyed(
                make(
                    NotificationKind::AgentBlocked,
                    severity,
                    titled(title, p.employee_name()),
                    detail(),
                ),
                "agent_help",
                p.text(&["message_id"]).or_else(agent_key),
            )
        }
        EventKind::AgentHandover if p.handover_reason().is_some_and(|r| !r.switches_model()) => {
            // A handover written because the run stopped (paused, interrupted,
            // reassigned), not because the model changed.
            let reason = p.handover_reason()?;
            let who = p.employee_name();
            let title = match (reason, who) {
                (HandoverReason::Paused, Some(n)) => format!("{n} paused; progress saved"),
                (HandoverReason::Paused, None) => "Agent paused; progress saved".to_string(),
                (HandoverReason::Interrupted, Some(n)) => {
                    format!("{n} was interrupted; progress saved")
                }
                (HandoverReason::Interrupted, None) => {
                    "Agent was interrupted; progress saved".to_string()
                }
                (_, Some(n)) => format!("{n}'s work was handed over"),
                (_, None) => "Agent's work was handed over".to_string(),
            };
            keyed(
                make(
                    NotificationKind::SystemNotice,
                    Severity::Info,
                    title,
                    p.handover_detail().unwrap_or_else(|| summary.to_string()),
                ),
                "agent_handover",
                agent_key(),
            )
        }
        EventKind::AgentHandover | EventKind::AgentModelSwitched | EventKind::ModelFallback => {
            let from = p.text(&["from_model", "from", "previous_model"]);
            let to = p.text(&["to_model", "to", "model", "new_model"]);
            let handover = (event.kind == EventKind::AgentHandover)
                .then(|| p.handover_reason())
                .flatten();
            let title = match (from, to, handover) {
                (Some(from), Some(to), _) => format!("Agent switched model: {from} -> {to}"),
                (None, Some(to), _) => format!("Agent switched to {to}"),
                (_, _, Some(reason)) => format!(
                    "{} switching model: {}",
                    p.employee_name().unwrap_or_else(|| "Agent".to_string()),
                    reason.why()
                ),
                _ => titled("Agent switched model", p.employee_name()),
            };
            let body = if handover.is_some() {
                p.handover_detail().unwrap_or_else(detail)
            } else {
                detail()
            };
            // A handover report and the switch itself describe one occurrence.
            keyed(
                make(
                    NotificationKind::AgentSwitchedProvider,
                    Severity::Info,
                    title,
                    body,
                ),
                "agent_switch",
                agent_key(),
            )
        }
        EventKind::AgentResumed | EventKind::AgentRecovered => keyed(
            make(
                NotificationKind::AgentResumed,
                Severity::Info,
                titled("Agent resumed", p.employee_name()),
                summary.to_string(),
            ),
            "agent_resumed",
            agent_key(),
        ),
        EventKind::AccountHealthChanged => {
            let status = p.text(&["status"])?.to_ascii_lowercase();
            let error_kind = p
                .text(&["error_kind", "last_error_kind"])
                .unwrap_or_default()
                .to_ascii_lowercase();
            let usage = ["quota", "rate", "limit", "credit", "billing"]
                .iter()
                .any(|w| error_kind.contains(w));
            let name = p.text(&["account_name", "display_name"]);
            let account_key = entities.account.map(|a| a.to_string());
            let body = if summary.is_empty() {
                error_kind.clone()
            } else {
                summary.to_string()
            };
            match (status.as_str(), usage) {
                ("unavailable", true) => keyed(
                    make(
                        NotificationKind::UsageLimitReached,
                        Severity::Warning,
                        titled("Usage limit reached", name),
                        body,
                    ),
                    "account_limit",
                    account_key,
                ),
                ("unavailable", false) => keyed(
                    make(
                        NotificationKind::CriticalIssue,
                        Severity::Warning,
                        titled("Account unavailable", name),
                        body,
                    ),
                    "account_unavailable",
                    account_key,
                ),
                ("degraded", true) => keyed(
                    make(
                        NotificationKind::UsageLimitReached,
                        Severity::Info,
                        titled("Account rate limited", name),
                        body,
                    ),
                    "account_limit",
                    account_key,
                ),
                // Healthy, unknown and transient degradation are routine.
                _ => return None,
            }
        }
        EventKind::ProjectUpdated => {
            let status = p
                .text(&["status", "to", "new_status"])?
                .to_ascii_lowercase();
            if !matches!(status.as_str(), "completed" | "complete" | "done") {
                return None;
            }
            keyed(
                make(
                    NotificationKind::MilestoneReached,
                    Severity::Success,
                    titled(
                        "Project completed",
                        p.text(&["project_name", "name", "title"]),
                    ),
                    summary.to_string(),
                ),
                "project_completed",
                entities.project.map(|x| x.to_string()),
            )
        }
        EventKind::EmergencyStop => make(
            NotificationKind::CriticalIssue,
            Severity::Critical,
            "Emergency stop activated".into(),
            detail(),
        ),
        EventKind::DeviceStopIncomplete => make(
            NotificationKind::CriticalIssue,
            Severity::Critical,
            "Check your paired devices after the emergency stop".into(),
            summary.to_string(),
        ),
        EventKind::EmergencyResume => make(
            NotificationKind::SystemNotice,
            Severity::Info,
            "Work resumed after emergency stop".into(),
            summary.to_string(),
        ),
        EventKind::OrdersInContent => {
            let who = p.employee_name().unwrap_or_else(|| "An employee".into());
            let key = p
                .text(&["run_id"])
                .map(|run| format!("{run}:{}", p.text(&["tool"]).unwrap_or_default()));
            keyed(
                make(
                    NotificationKind::SystemNotice,
                    Severity::Info,
                    "A text tried to give orders".into(),
                    format!(
                        "{who} read something that tries to give AI employees orders ({summary}). \
                         {who} was told not to follow it and goes on working. Nothing to do, unless \
                         you did not expect that text."
                    ),
                ),
                "orders_in_content",
                key,
            )
        }
        EventKind::ManagerReassigned => make(
            NotificationKind::SystemNotice,
            Severity::Info,
            titled("Manager reassigned", p.employee_name()),
            summary.to_string(),
        ),
        EventKind::WorkflowNeedsApproval => {
            // Each reminder is news of its own, so it gets its own key.
            let reminder = p.text(&["reminders"]).filter(|n| n != "0");
            let title = match reminder {
                Some(_) => "Automation still waiting for your answer",
                None => "Automation needs your answer",
            };
            let key = p.text(&["workflow_run_id"]).map(|run| {
                let step = p.text(&["step_id"]).unwrap_or_default();
                match &reminder {
                    Some(n) => format!("{run}:{step}:{n}"),
                    None => format!("{run}:{step}"),
                }
            });
            keyed(
                make(
                    NotificationKind::ApprovalNeeded,
                    Severity::Warning,
                    titled(title, p.text(&["workflow_name"])),
                    p.text(&["prompt"]).unwrap_or_else(detail),
                ),
                "automation_approval",
                key,
            )
        }
        EventKind::CompanyCreated
        | EventKind::CompanyUpdated
        | EventKind::CompanyDeleted
        | EventKind::DepartmentCreated
        | EventKind::DepartmentDeleted
        | EventKind::EmployeeHired
        | EventKind::EmployeeUpdated
        | EventKind::EmployeeStatusChanged
        | EventKind::EmployeeRetired
        | EventKind::ProjectCreated
        | EventKind::TaskCreated
        | EventKind::TaskAssigned
        | EventKind::AccountConnected
        | EventKind::AccountUpdated
        | EventKind::AccountRemoved
        | EventKind::ModelsDiscovered
        | EventKind::ModelRequestCompleted
        | EventKind::SettingsChanged
        | EventKind::AgentStarted
        | EventKind::AgentStatusChanged
        | EventKind::AgentPaused => return None,
        // The record of a notification already raised: notifying about it
        // would loop.
        EventKind::NotificationCreated => return None,
        // Kinds added to the core enum after this mapping was written are
        // not notified until someone decides how they should read.
        #[allow(unreachable_patterns)]
        _ => return None,
    })
}
