//! Notification data model.

use aai_core::id::{AccountId, CompanyId, EmployeeId, ProjectId, TaskId};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::fmt;
use std::str::FromStr;
use uuid::Uuid;

/// Identifier of a notification (UUIDv7, time ordered like every other id).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct NotificationId(pub Uuid);

impl NotificationId {
    pub fn new() -> Self {
        Self(Uuid::now_v7())
    }
}

impl Default for NotificationId {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Display for NotificationId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl FromStr for NotificationId {
    type Err = uuid::Error;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Uuid::parse_str(s).map(Self)
    }
}

/// How urgently the user should look. Ordered: `Info < Success < Warning < Critical`.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    #[default]
    Info,
    Success,
    Warning,
    Critical,
}

impl Severity {
    /// Wire name, as serialised.
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Info => "info",
            Self::Success => "success",
            Self::Warning => "warning",
            Self::Critical => "critical",
        }
    }

    pub(crate) fn rank(&self) -> i64 {
        match self {
            Self::Info => 0,
            Self::Success => 1,
            Self::Warning => 2,
            Self::Critical => 3,
        }
    }

    pub(crate) fn from_rank(rank: i64) -> Option<Self> {
        Some(match rank {
            0 => Self::Info,
            1 => Self::Success,
            2 => Self::Warning,
            3 => Self::Critical,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NotificationKind {
    TaskCompleted,
    MilestoneReached,
    AgentBlocked,
    AgentFailed,
    ApprovalNeeded,
    UsageLimitReached,
    AgentSwitchedProvider,
    AgentResumed,
    DepartmentBehind,
    CriticalIssue,
    SystemNotice,
}

impl NotificationKind {
    pub const ALL: [NotificationKind; 11] = [
        Self::TaskCompleted,
        Self::MilestoneReached,
        Self::AgentBlocked,
        Self::AgentFailed,
        Self::ApprovalNeeded,
        Self::UsageLimitReached,
        Self::AgentSwitchedProvider,
        Self::AgentResumed,
        Self::DepartmentBehind,
        Self::CriticalIssue,
        Self::SystemNotice,
    ];

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::TaskCompleted => "task_completed",
            Self::MilestoneReached => "milestone_reached",
            Self::AgentBlocked => "agent_blocked",
            Self::AgentFailed => "agent_failed",
            Self::ApprovalNeeded => "approval_needed",
            Self::UsageLimitReached => "usage_limit_reached",
            Self::AgentSwitchedProvider => "agent_switched_provider",
            Self::AgentResumed => "agent_resumed",
            Self::DepartmentBehind => "department_behind",
            Self::CriticalIssue => "critical_issue",
            Self::SystemNotice => "system_notice",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.as_str() == s)
    }
}

/// The entities a notification is about, so the UI can link to them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct EntityRefs {
    #[serde(default)]
    pub task: Option<TaskId>,
    #[serde(default)]
    pub project: Option<ProjectId>,
    #[serde(default)]
    pub employee: Option<EmployeeId>,
    #[serde(default)]
    pub company: Option<CompanyId>,
    #[serde(default)]
    pub account: Option<AccountId>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Notification {
    pub id: NotificationId,
    pub kind: NotificationKind,
    pub severity: Severity,
    pub title: String,
    pub body: String,
    pub entities: EntityRefs,
    pub created_at: DateTime<Utc>,
    pub read_at: Option<DateTime<Utc>>,
    pub dismissed_at: Option<DateTime<Utc>>,
}

/// A notification to raise.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewNotification {
    pub kind: NotificationKind,
    pub severity: Severity,
    pub title: String,
    pub body: String,
    pub entities: EntityRefs,
    /// Notifications with the same key inside the de-duplication window are
    /// collapsed into one. `None` uses kind + title + body + entities, i.e.
    /// only identical notifications collapse. Set it explicitly when
    /// differently worded notifications describe the same condition.
    pub dedupe_key: Option<String>,
}

impl NewNotification {
    pub fn new(kind: NotificationKind, severity: Severity, title: impl Into<String>) -> Self {
        Self {
            kind,
            severity,
            title: title.into(),
            body: String::new(),
            entities: EntityRefs::default(),
            dedupe_key: None,
        }
    }

    pub fn body(mut self, body: impl Into<String>) -> Self {
        self.body = body.into();
        self
    }

    pub fn entities(mut self, entities: EntityRefs) -> Self {
        self.entities = entities;
        self
    }

    pub fn dedupe_key(mut self, key: impl Into<String>) -> Self {
        self.dedupe_key = Some(key.into());
        self
    }

    /// The key actually used for de-duplication.
    pub fn effective_dedupe_key(&self) -> String {
        match &self.dedupe_key {
            Some(key) => key.clone(),
            None => {
                let e = &self.entities;
                let id = |v: Option<String>| v.unwrap_or_default();
                format!(
                    "{}|{}|{}|{}|{}|{}|{}|{}",
                    self.kind.as_str(),
                    self.title,
                    self.body,
                    id(e.task.map(|x| x.to_string())),
                    id(e.project.map(|x| x.to_string())),
                    id(e.employee.map(|x| x.to_string())),
                    id(e.company.map(|x| x.to_string())),
                    id(e.account.map(|x| x.to_string())),
                )
            }
        }
    }
}

/// Filters for listing notifications. Dismissed notifications are hidden unless asked for.
#[derive(Debug, Clone, Default)]
pub struct NotificationFilter {
    pub unread_only: bool,
    pub include_dismissed: bool,
    /// Keep only these kinds; empty keeps all.
    pub kinds: Vec<NotificationKind>,
    pub min_severity: Option<Severity>,
    pub task: Option<TaskId>,
    pub project: Option<ProjectId>,
    pub employee: Option<EmployeeId>,
    pub company: Option<CompanyId>,
    pub account: Option<AccountId>,
    /// Clamped to 1..=500; `0` means 50.
    pub limit: u32,
    /// Rows to skip. Kept for compatibility: SQLite still reads every
    /// skipped row, so deep pages get slower. Prefer `after`.
    pub offset: u32,
    /// Continue after this notification (keyset paging): pass
    /// [`NotificationCursor::after`] of the last one of the previous page.
    /// Any `offset` is applied after the cursor.
    pub after: Option<NotificationCursor>,
}

/// Where a page of [`NotificationFilter`] results resumes, in the listing
/// order (unread first, then newest first).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct NotificationCursor {
    pub read: bool,
    pub created_at: DateTime<Utc>,
    pub id: NotificationId,
}

impl NotificationCursor {
    /// The cursor that continues after `n`.
    pub fn after(n: &Notification) -> Self {
        Self {
            read: n.read_at.is_some(),
            created_at: n.created_at,
            id: n.id,
        }
    }
}
