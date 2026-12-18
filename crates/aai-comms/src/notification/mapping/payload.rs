//! Typed reads from an event's JSON payload.

use super::*;

/// Why the runtime wrote a handover report (`aai-runtime`'s `HandoverReason`,
/// serialised as `{"type": "<snake_case>", "detail": ...}`). Mirrored here
/// because this crate does not depend on the runtime.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum HandoverReason {
    UsageLimit,
    ProviderUnavailable,
    ModelIncompatible,
    Interrupted,
    Paused,
    Reassigned,
}

impl HandoverReason {
    pub(super) fn parse(s: &str) -> Option<Self> {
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
    pub(super) fn switches_model(self) -> bool {
        matches!(
            self,
            Self::UsageLimit | Self::ProviderUnavailable | Self::ModelIncompatible
        )
    }

    pub(super) fn why(self) -> &'static str {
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
pub(super) struct Payload<'a>(pub(super) &'a Value);

impl Payload<'_> {
    /// First non-empty string (or number, rendered) under any of `keys`.
    pub(super) fn text(&self, keys: &[&str]) -> Option<String> {
        keys.iter().find_map(|k| match self.0.get(k) {
            Some(Value::String(s)) if !s.trim().is_empty() => Some(s.trim().to_string()),
            Some(Value::Number(n)) => Some(n.to_string()),
            _ => None,
        })
    }

    pub(super) fn id<T: FromStr>(&self, keys: &[&str]) -> Option<T> {
        keys.iter().find_map(|k| {
            self.0
                .get(k)
                .and_then(Value::as_str)
                .and_then(|s| s.parse().ok())
        })
    }

    pub(super) fn entities(&self) -> EntityRefs {
        EntityRefs {
            task: self.id(&["task_id", "task"]),
            project: self.id(&["project_id", "project"]),
            employee: self.id(&["employee_id", "employee", "agent_id"]),
            company: self.id(&["company_id", "company"]),
            account: self.id(&["account_id", "account"]),
        }
    }

    pub(super) fn task_name(&self) -> Option<String> {
        self.text(&["task_title", "title", "task_name"])
    }

    pub(super) fn employee_name(&self) -> Option<String> {
        self.text(&["employee_name", "agent_name"])
    }

    /// The handover reason, as an object with a `type` (what the runtime
    /// publishes) or as a bare string.
    pub(super) fn handover_reason(&self) -> Option<HandoverReason> {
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
    pub(super) fn handover_detail(&self) -> Option<String> {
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
    pub(super) fn approval_body(&self, summary: &str) -> Option<String> {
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
    pub(super) fn awaits_approval(&self) -> bool {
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
