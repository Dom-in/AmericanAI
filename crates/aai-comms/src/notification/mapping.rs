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
/// | `ManagerReassigned` | `SystemNotice` |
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
        EventKind::EmergencyResume => make(
            NotificationKind::SystemNotice,
            Severity::Info,
            "Work resumed after emergency stop".into(),
            summary.to_string(),
        ),
        EventKind::ManagerReassigned => make(
            NotificationKind::SystemNotice,
            Severity::Info,
            titled("Manager reassigned", p.employee_name()),
            summary.to_string(),
        ),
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

/// Why the runtime wrote a handover report (`aai-runtime`'s `HandoverReason`,
/// serialised as `{"type": "<snake_case>", "detail": ...}`). Mirrored here
/// because this crate does not depend on the runtime.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HandoverReason {
    UsageLimit,
    ProviderUnavailable,
    ModelIncompatible,
    Interrupted,
    Paused,
    Reassigned,
}

impl HandoverReason {
    fn parse(s: &str) -> Option<Self> {
        Some(match s.trim().to_ascii_lowercase().as_str() {
            "usage_limit" => Self::UsageLimit,
            "provider_unavailable" => Self::ProviderUnavailable,
            "model_incompatible" => Self::ModelIncompatible,
            "interrupted" => Self::Interrupted,
            "paused" => Self::Paused,
            "reassigned" => Self::Reassigned,
            _ => return None,
        })
    }

    /// Whether the handover is followed by another model taking over.
    fn switches_model(self) -> bool {
        matches!(
            self,
            Self::UsageLimit | Self::ProviderUnavailable | Self::ModelIncompatible
        )
    }

    fn why(self) -> &'static str {
        match self {
            Self::UsageLimit => "usage limit reached",
            Self::ProviderUnavailable => "provider unavailable",
            Self::ModelIncompatible => "the model could not handle the request",
            Self::Interrupted => "the app was interrupted",
            Self::Paused => "the run was paused",
            Self::Reassigned => "the work was reassigned",
        }
    }
}

/// Defensive reader over an event payload.
struct Payload<'a>(&'a Value);

impl Payload<'_> {
    /// First non-empty string (or number, rendered) under any of `keys`.
    fn text(&self, keys: &[&str]) -> Option<String> {
        keys.iter().find_map(|k| match self.0.get(k) {
            Some(Value::String(s)) if !s.trim().is_empty() => Some(s.trim().to_string()),
            Some(Value::Number(n)) => Some(n.to_string()),
            _ => None,
        })
    }

    fn id<T: FromStr>(&self, keys: &[&str]) -> Option<T> {
        keys.iter().find_map(|k| {
            self.0
                .get(k)
                .and_then(Value::as_str)
                .and_then(|s| s.parse().ok())
        })
    }

    fn entities(&self) -> EntityRefs {
        EntityRefs {
            task: self.id(&["task_id", "task"]),
            project: self.id(&["project_id", "project"]),
            employee: self.id(&["employee_id", "employee", "agent_id"]),
            company: self.id(&["company_id", "company"]),
            account: self.id(&["account_id", "account"]),
        }
    }

    fn task_name(&self) -> Option<String> {
        self.text(&["task_title", "title", "task_name"])
    }

    fn employee_name(&self) -> Option<String> {
        self.text(&["employee_name", "agent_name"])
    }

    /// The handover reason, as an object with a `type` (what the runtime
    /// publishes) or as a bare string.
    fn handover_reason(&self) -> Option<HandoverReason> {
        match self.0.get("reason")? {
            Value::String(s) => HandoverReason::parse(s),
            Value::Object(o) => o
                .get("type")
                .and_then(Value::as_str)
                .and_then(HandoverReason::parse),
            _ => None,
        }
    }

    /// The handover reason's own detail (e.g. the provider's error message).
    fn handover_detail(&self) -> Option<String> {
        self.0
            .get("reason")
            .and_then(|r| r.get("detail"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|d| !d.is_empty())
            .map(|d| d.to_string())
    }

    /// A sentence for a held tool call: who asked, which tool, what for.
    /// `None` when the payload names no tool (a free-text approval reason
    /// is then shown as it is).
    fn approval_body(&self, summary: &str) -> Option<String> {
        let tool = self.text(&["tool", "tool_name", "action"])?;
        let who = self
            .employee_name()
            .unwrap_or_else(|| "An AI employee".to_string());
        let risk = self
            .text(&["risk", "risk_level"])
            .map(|r| format!(" ({} risk)", r.to_ascii_lowercase()))
            .unwrap_or_default();
        // aai-tools' event summary is "Approval needed: <what the call does>".
        let what = self.text(&["summary", "description"]).or_else(|| {
            let s = summary.trim();
            let s = s
                .strip_prefix("Approval needed:")
                .map(str::trim)
                .unwrap_or(s);
            (!s.is_empty()).then(|| s.to_string())
        });
        Some(match what {
            Some(what) => format!(
                "{who} asked to use {tool}{risk}: {}. Nothing runs until you approve it.",
                what.trim_end_matches('.')
            ),
            None => format!("{who} asked to use {tool}{risk}. Nothing runs until you approve it."),
        })
    }

    /// Whether a blocked agent is waiting for the user's approval.
    fn awaits_approval(&self) -> bool {
        let flag = ["approval_required", "needs_approval", "awaiting_approval"]
            .iter()
            .any(|k| self.0.get(k).and_then(Value::as_bool) == Some(true));
        let stated = self
            .text(&["blocked_on", "reason_kind", "kind", "status", "reason"])
            .is_some_and(|s| s.to_ascii_lowercase().contains("approval"));
        // The tool registry's held calls carry an approval id.
        let held = self.0.get("approval_id").is_some_and(|v| !v.is_null());
        flag || stated || held
    }
}
