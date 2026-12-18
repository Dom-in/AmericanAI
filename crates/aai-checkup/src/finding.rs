//! What a checkup returns: findings, the fixes they offer, and the report.

use aai_core::{ApprovalPolicy, RiskLevel};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// How much a finding matters. Ordered: `Info < Warn < High`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    /// Worth knowing; nothing is at risk.
    Info,
    /// Something is weaker or less reliable than it should be.
    Warn,
    /// Data, money or the machine is exposed; act soon.
    High,
}

/// Whether a finding is about the setup, or says that a check could not run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FindingKind {
    Problem,
    /// The check failed to read what it needed; the explanation says why.
    /// Never treated as "all clear".
    CouldNotCheck,
}

/// The thing a finding is about.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Subject {
    /// `company`, `employee`, `mcp_server`, `mcp_tool`, `skill_package`,
    /// `bridge_peer`, `run`, `task`, `account`, `tool`.
    pub kind: String,
    pub id: String,
    /// Display name, when there is one.
    pub name: Option<String>,
}

impl Subject {
    pub fn new(kind: &str, id: impl Into<String>, name: Option<String>) -> Self {
        Self {
            kind: kind.to_string(),
            id: id.into(),
            name,
        }
    }
}

/// A change the application may make **after the owner clicks**. This crate
/// never applies anything; it only describes the change. Every action here
/// makes the setup stricter or opens a screen, never looser.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum FixAction {
    /// Only navigates; the owner finishes the change on that screen (used
    /// where the change needs input, such as a new password).
    OpenScreen {
        route: String,
    },
    /// Start a manual backup into the default backups folder.
    BackUpNow,
    SetCompanyApprovalPolicy {
        company_id: String,
        policy: ApprovalPolicy,
    },
    RequireRecruitmentApproval {
        company_id: String,
    },
    SetEmployeeDecisionAuthority {
        employee_id: String,
        level: RiskLevel,
    },
    /// Set `requires_approval` on one MCP tool's policy.
    RequireMcpToolApproval {
        server_id: String,
        tool: String,
    },
    DisableSkillPackage {
        package_id: String,
    },
    /// Revoke a paired Bridge device (it has to pair again to come back).
    RevokeBridgePeer {
        device_id: String,
    },
}

/// A fix offered with a finding: the button label and what it does.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Fix {
    pub label: String,
    #[serde(flatten)]
    pub action: FixAction,
}

impl Fix {
    pub fn new(label: impl Into<String>, action: FixAction) -> Self {
        Self {
            label: label.into(),
            action,
        }
    }

    pub fn open(label: impl Into<String>, route: impl Into<String>) -> Self {
        Self::new(
            label,
            FixAction::OpenScreen {
                route: route.into(),
            },
        )
    }
}

/// One result of a checkup.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Finding {
    /// Stable id (`AAI-SEC-001`); see [`crate::ids`]. The same problem keeps
    /// its id across versions so the owner and support can refer to it.
    pub id: String,
    pub kind: FindingKind,
    pub severity: Severity,
    /// One line, plain language.
    pub title: String,
    /// Why it matters and what to do, plain language.
    pub explanation: String,
    pub subject: Option<Subject>,
    /// Supporting facts, one per line (counts, dates, ids).
    pub details: Vec<String>,
    pub fix: Option<Fix>,
}

impl Finding {
    pub fn new(id: &str, severity: Severity, title: impl Into<String>) -> Self {
        Self {
            id: id.to_string(),
            kind: FindingKind::Problem,
            severity,
            title: title.into(),
            explanation: String::new(),
            subject: None,
            details: Vec::new(),
            fix: None,
        }
    }

    pub fn explain(mut self, text: impl Into<String>) -> Self {
        self.explanation = text.into();
        self
    }

    pub fn about(mut self, subject: Subject) -> Self {
        self.subject = Some(subject);
        self
    }

    pub fn detail(mut self, line: impl Into<String>) -> Self {
        self.details.push(line.into());
        self
    }

    pub fn fix(mut self, fix: Fix) -> Self {
        self.fix = Some(fix);
        self
    }

    /// The finding a check group reports instead of its results when it
    /// could not read what it needed.
    pub fn could_not_check(id: &str, area: &str, reason: &str) -> Self {
        Self {
            id: id.to_string(),
            kind: FindingKind::CouldNotCheck,
            severity: Severity::Warn,
            title: format!("Could not check {area}"),
            explanation: format!(
                "could not check: {reason}. Nothing is known about this area until the check runs again successfully."
            ),
            subject: None,
            details: Vec::new(),
            fix: None,
        }
    }
}

/// How one group of checks went.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum CheckStatus {
    Ran { findings: usize },
    CouldNotCheck { reason: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckSummary {
    /// Id prefix of the group, e.g. `AAI-BAK`.
    pub group: String,
    /// Plain-language name of the area, e.g. "backups".
    pub area: String,
    pub status: CheckStatus,
}

/// Everything one checkup found.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Report {
    pub generated_at: DateTime<Utc>,
    /// Most severe first, then by id.
    pub findings: Vec<Finding>,
    /// Every group that was run, in order, with whether it could run.
    pub checks: Vec<CheckSummary>,
}

impl Report {
    /// Findings with the given id.
    pub fn with_id<'a>(&'a self, id: &'a str) -> impl Iterator<Item = &'a Finding> + 'a {
        self.findings.iter().filter(move |f| f.id == id)
    }

    /// The most severe problem found, if any (could-not-check findings count).
    pub fn worst(&self) -> Option<Severity> {
        self.findings.iter().map(|f| f.severity).max()
    }

    /// True when every group ran and nothing was found.
    pub fn all_clear(&self) -> bool {
        self.findings.is_empty()
            && self
                .checks
                .iter()
                .all(|c| matches!(c.status, CheckStatus::Ran { .. }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fix_serialises_flat_with_an_action_tag() {
        let fix = Fix::new(
            "Ask before risky actions",
            FixAction::SetCompanyApprovalPolicy {
                company_id: "c1".into(),
                policy: ApprovalPolicy::AskForHighRisk,
            },
        );
        let v = serde_json::to_value(&fix).unwrap();
        assert_eq!(v["action"], "set_company_approval_policy");
        assert_eq!(v["policy"], "ask_for_high_risk");
        assert_eq!(v["label"], "Ask before risky actions");
        let back: Fix = serde_json::from_value(v).unwrap();
        assert_eq!(back, fix);
    }

    #[test]
    fn severity_orders_info_warn_high() {
        assert!(Severity::Info < Severity::Warn && Severity::Warn < Severity::High);
    }

    #[test]
    fn could_not_check_says_so_in_plain_words() {
        let f = Finding::could_not_check("AAI-BAK-000", "backups", "disk on fire");
        assert_eq!(f.kind, FindingKind::CouldNotCheck);
        assert!(f.explanation.starts_with("could not check: disk on fire"));
    }
}
