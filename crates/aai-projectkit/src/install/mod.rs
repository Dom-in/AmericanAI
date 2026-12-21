//! Installing a missing prerequisite at the owner's request.
//!
//! The popup shows a missing tool with **Download** and **Cancel**. Cancel
//! records nothing (the popup hides it for the session; "Remind me later"
//! hides it until a time, in memory only). Download by a person creates an
//! [`InstallRequest`]: a task for the chosen employee (default: the
//! company's top boss) to run exactly the recipe's command. The click is the
//! owner's consent for that one command: one use, within 30 minutes, bound
//! to the command's SHA-256. Any other command goes through normal approval.
//! Windows UAC prompts reach the owner as usual; nothing suppresses them.
//! After the command, the backend verifies with the recipe's fixed probe and
//! posts the result as a notification, then prerequisites are re-detected.

mod dismiss;
mod recipes;
mod service;
mod store;

pub use dismiss::{DismissalBook, MAX_DISMISS_DAYS};
pub(crate) use recipes::{DOTNET_SDK_8, GIT, NODE_LTS, PWSH, RUST};
pub use recipes::{InstallRecipe, RECIPES, recipe_for};
pub use service::{
    AssigneeDirectory, InstallNotifier, InstallService, InstallTaskSink, PREAPPROVAL_MINUTES,
    PreapprovalUse, command_line_of, command_sha256,
};

use crate::error::{KitResult, ProjectKitError};
use crate::prereq::PrereqReport;
use aai_core::id::{CompanyId, EmployeeId, TaskId};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// Who asked for an install, as recorded: the user and session of the
/// verified human [`aai_security::Actor`] that clicked Download. Built only
/// from such an actor ([`RequestedBy::from_actor`]); not deserialisable.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RequestedBy {
    pub user: String,
    pub session: String,
}

impl RequestedBy {
    /// The person behind `actor`. Employees, the system and devices are refused.
    pub fn from_actor(actor: &aai_security::Actor, what: &str) -> KitResult<Self> {
        let human = actor.human().ok_or_else(|| {
            ProjectKitError::NotAuthorised(format!(
                "only the owner, signed in, can {what}; {} cannot",
                actor.kind().as_str()
            ))
        })?;
        Ok(Self {
            user: human.user_id().to_string(),
            session: human.session_id().to_string(),
        })
    }
}

/// One missing tool for the popup (field names match the desktop's `MissingPrereq`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MissingPrereq {
    pub id: String,
    pub name: String,
    pub needed_by: String,
    pub package: String,
    pub publisher: String,
    pub command: String,
    pub recipe_source_url: String,
    pub winget_available: bool,
    pub fallback_url: Option<String>,
    pub dismissed_until: Option<DateTime<Utc>>,
}

/// Missing prerequisites that have an install recipe, in report order.
/// Missing items without a recipe (a Rust component) stay in the plain report only.
pub fn missing_prereqs(
    report: &PrereqReport,
    dismissals: &DismissalBook,
    now: DateTime<Utc>,
) -> KitResult<Vec<MissingPrereq>> {
    let mut out = Vec::new();
    for item in report.missing() {
        let Some(r) = recipe_for(&item.id) else {
            continue;
        };
        out.push(MissingPrereq {
            id: item.id.clone(),
            name: r.name.into(),
            needed_by: item.needed_by.clone(),
            package: r.package.into(),
            publisher: r.publisher.into(),
            command: r.command(false),
            recipe_source_url: r.source_url.into(),
            winget_available: report.winget_available,
            fallback_url: Some(r.fallback_url.into()),
            dismissed_until: dismissals.until(&item.id, now)?,
        });
    }
    Ok(out)
}

/// Merge lists from several repositories: one entry per tool, needs joined.
pub fn merge_missing(lists: Vec<Vec<MissingPrereq>>) -> Vec<MissingPrereq> {
    let mut out: Vec<MissingPrereq> = Vec::new();
    for m in lists.into_iter().flatten() {
        match out.iter_mut().find(|x| x.id == m.id) {
            Some(x) if !x.needed_by.contains(&m.needed_by) => {
                x.needed_by = format!("{}; {}", x.needed_by, m.needed_by);
            }
            Some(_) => {}
            None => out.push(m),
        }
    }
    out
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Assignee {
    Boss,
    Employee { employee_id: EmployeeId },
}

/// An employee as the app's directory reports them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssigneeCandidate {
    pub employee_id: EmployeeId,
    pub name: String,
    pub role_label: String,
    pub is_boss: bool,
    /// Active (not suspended or retired).
    pub active: bool,
    /// Holds `shell.run` under their permission preset.
    pub can_run_commands: bool,
}

/// An entry of "Who installs it" (matches the desktop's `AssigneeOption`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssigneeOption {
    pub employee_id: EmployeeId,
    pub name: String,
    pub role_label: String,
    pub is_boss: bool,
    pub can_install: bool,
    pub reason: Option<String>,
}

impl From<AssigneeCandidate> for AssigneeOption {
    fn from(c: AssigneeCandidate) -> Self {
        let reason = if !c.active {
            Some("suspended or retired".to_string())
        } else if !c.can_run_commands {
            Some("their permissions do not allow running commands".to_string())
        } else {
            None
        };
        Self {
            employee_id: c.employee_id,
            name: c.name,
            role_label: c.role_label,
            is_boss: c.is_boss,
            can_install: reason.is_none(),
            reason,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InstallState {
    Waiting,
    Installing,
    Installed,
    Failed,
}

impl InstallState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Waiting => "waiting",
            Self::Installing => "installing",
            Self::Installed => "installed",
            Self::Failed => "failed",
        }
    }

    pub fn parse(s: &str) -> KitResult<Self> {
        Ok(match s {
            "waiting" => Self::Waiting,
            "installing" => Self::Installing,
            "installed" => Self::Installed,
            "failed" => Self::Failed,
            other => {
                return Err(
                    aai_storage::StorageError::Corrupt(format!("install state {other:?}")).into(),
                );
            }
        })
    }

    pub fn is_final(self) -> bool {
        matches!(self, Self::Installed | Self::Failed)
    }
}

/// The answer to Download (matches the desktop's `InstallRequest`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstallRequest {
    pub request_id: uuid::Uuid,
    pub prereq_id: String,
    pub assignee: Assignee,
    pub accept_licence: bool,
    pub requested_at: DateTime<Utc>,
}

/// Status for polling (matches the desktop's `InstallStatus`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstallStatus {
    pub request_id: uuid::Uuid,
    pub prereq_id: String,
    pub state: InstallState,
    pub assignee_name: Option<String>,
    pub version: Option<String>,
    pub error: Option<String>,
    pub details: Option<String>,
    pub updated_at: DateTime<Utc>,
}

/// The full, audit-ready record of a request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct InstallRecord {
    pub id: uuid::Uuid,
    pub prereq_id: String,
    pub recipe_id: String,
    pub package: String,
    pub company_id: CompanyId,
    pub assignee: Assignee,
    pub assigned_employee_id: EmployeeId,
    pub assignee_name: String,
    pub task_id: Option<TaskId>,
    pub command: String,
    pub command_sha256: String,
    pub accept_licence: bool,
    pub requested_by: RequestedBy,
    pub requested_at: DateTime<Utc>,
    pub preapproval_expires_at: DateTime<Utc>,
    pub preapproval_used_at: Option<DateTime<Utc>>,
    pub state: InstallState,
    pub exit_code: Option<i32>,
    pub version: Option<String>,
    pub error: Option<String>,
    pub details: Option<String>,
    pub updated_at: DateTime<Utc>,
    pub finished_at: Option<DateTime<Utc>>,
}

impl InstallRecord {
    pub fn status(&self) -> InstallStatus {
        InstallStatus {
            request_id: self.id,
            prereq_id: self.prereq_id.clone(),
            state: self.state,
            assignee_name: Some(self.assignee_name.clone()),
            version: self.version.clone(),
            error: self.error.clone(),
            details: self.details.clone(),
            updated_at: self.updated_at,
        }
    }
}
