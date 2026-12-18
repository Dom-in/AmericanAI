//! Channel model.

use crate::error::CommsError;
use crate::guard::GuardConfig;
use crate::participant::Participant;
use aai_core::id::{ChannelId, CompanyId, DepartmentId, ProjectId, TaskId};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// What a channel is for. Scoped kinds carry the id of the entity they belong to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "type", content = "id", rename_all = "snake_case")]
pub enum ChannelKind {
    /// Private conversation between exactly two participants; unique per pair.
    Direct,
    /// Free-form group channel.
    Team,
    Department(DepartmentId),
    Project(ProjectId),
    /// Company-wide announcements; only the owner, the system and employees
    /// the [`crate::Directory`] allows may post. One per company.
    Announcements,
    /// The discussion attached to a task. One per task, open to every
    /// employee of the task's company (and to the owner and the system) so
    /// reviewers and replacement models can always read it; closed to
    /// employees of other companies.
    Task(TaskId),
}

impl ChannelKind {
    /// Storage discriminant.
    pub fn tag(&self) -> &'static str {
        match self {
            Self::Direct => "direct",
            Self::Team => "team",
            Self::Department(_) => "department",
            Self::Project(_) => "project",
            Self::Announcements => "announcements",
            Self::Task(_) => "task",
        }
    }

    pub(crate) fn scope_id(&self) -> Option<String> {
        match self {
            Self::Department(id) => Some(id.to_string()),
            Self::Project(id) => Some(id.to_string()),
            Self::Task(id) => Some(id.to_string()),
            Self::Direct | Self::Team | Self::Announcements => None,
        }
    }

    pub(crate) fn from_parts(tag: &str, scope: Option<&str>) -> Result<Self, CommsError> {
        let corrupt = || CommsError::corrupt(format!("channel kind {tag:?} with scope {scope:?}"));
        let scoped = || scope.ok_or_else(corrupt);
        Ok(match tag {
            "direct" => Self::Direct,
            "team" => Self::Team,
            "announcements" => Self::Announcements,
            "department" => Self::Department(scoped()?.parse().map_err(|_| corrupt())?),
            "project" => Self::Project(scoped()?.parse().map_err(|_| corrupt())?),
            "task" => Self::Task(scoped()?.parse().map_err(|_| corrupt())?),
            _ => return Err(corrupt()),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Channel {
    pub id: ChannelId,
    /// Absent for direct channels and for task discussions whose company
    /// could not be determined when they were created (legacy rows).
    pub company_id: Option<CompanyId>,
    pub kind: ChannelKind,
    pub name: String,
    pub topic: String,
    /// Chatter-guard override for this channel; `None` uses the service default.
    pub guard: Option<GuardConfig>,
    pub created_by: Participant,
    pub created_at: DateTime<Utc>,
    pub archived_at: Option<DateTime<Utc>>,
}

impl Channel {
    pub fn is_archived(&self) -> bool {
        self.archived_at.is_some()
    }
}

/// Input for [`crate::CommsService::create_channel`]. Only `Team`,
/// `Department` and `Project` channels are created this way; direct, task and
/// announcement channels have dedicated get-or-create functions.
#[derive(Debug, Clone)]
pub struct NewChannel {
    pub company_id: Option<CompanyId>,
    pub kind: ChannelKind,
    pub name: String,
    pub topic: String,
    pub created_by: Participant,
    /// Initial members in addition to the creator (and, for department
    /// channels, the department's current members from the directory).
    pub members: Vec<Participant>,
}

#[derive(Debug, Clone, Default)]
pub struct ChannelFilter {
    pub company_id: Option<CompanyId>,
    /// Storage tag of the kind to keep (see [`ChannelKind::tag`]).
    pub kind: Option<&'static str>,
    /// Only channels this participant is an explicit member of.
    pub member: Option<Participant>,
    pub include_archived: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChannelMember {
    pub participant: Participant,
    pub joined_at: DateTime<Utc>,
}
