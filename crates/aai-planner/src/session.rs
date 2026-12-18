//! Planning sessions: an objective, the revisions of its plan, and where the
//! session stands.

use crate::critique::CritiqueOutcome;
use crate::ids::PlanSessionId;
use crate::plan::Plan;
use crate::validate::ValidationIssue;
use crate::view::ContextDocument;
use aai_core::id::{CompanyId, EmployeeId, ProjectId, TaskId};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt;
use std::str::FromStr;

/// Who asked for, revised, approved or rejected something. Supplied by the
/// caller, who is responsible for having authenticated it.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PlannerActor {
    /// The human who owns the company.
    Owner { id: String },
    /// An AI employee (typically the CEO or a manager).
    Employee { id: EmployeeId },
    /// An automatic rule acting without a human, e.g. "auto-approve low risk".
    Policy { name: String },
}

impl PlannerActor {
    pub fn owner(id: impl Into<String>) -> Self {
        Self::Owner { id: id.into() }
    }

    pub fn is_owner(&self) -> bool {
        matches!(self, Self::Owner { .. })
    }

    pub(crate) fn problem(&self) -> Option<&'static str> {
        match self {
            Self::Owner { id } if id.trim().is_empty() => Some("the owner id is empty"),
            Self::Policy { name } if name.trim().is_empty() => Some("the policy name is empty"),
            _ => None,
        }
    }
}

impl fmt::Display for PlannerActor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Owner { id } => write!(f, "owner {id}"),
            Self::Employee { id } => write!(f, "employee {id}"),
            Self::Policy { name } => write!(f, "policy {name}"),
        }
    }
}

/// Whether the owner must approve before anything is applied. A plan or
/// replan containing a `needs_human_approval` task requires the owner
/// whatever this says.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OwnerApproval {
    #[default]
    Required,
    NotRequired,
}

/// Whether the owner must approve this plan under the given policy.
pub fn requires_owner_approval(plan: &Plan, policy: OwnerApproval) -> bool {
    policy == OwnerApproval::Required || plan.has_human_approval_tasks()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionStatus {
    /// A revision is being produced (or was interrupted: see `PlannerService::resume`).
    Drafting,
    /// The latest plan has unanswered questions that block tasks.
    NeedsAnswers,
    /// The latest plan is valid and waits for approval.
    AwaitingApproval,
    /// Approved; applying may start or resume.
    Approved,
    /// Everything of the approved plan has been created. Terminal.
    Applied,
    /// Terminal.
    Rejected,
    /// No valid plan could be produced. `PlannerService::resume` tries again.
    Failed,
}

impl SessionStatus {
    pub const ALL: [SessionStatus; 7] = [
        SessionStatus::Drafting,
        SessionStatus::NeedsAnswers,
        SessionStatus::AwaitingApproval,
        SessionStatus::Approved,
        SessionStatus::Applied,
        SessionStatus::Rejected,
        SessionStatus::Failed,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            SessionStatus::Drafting => "drafting",
            SessionStatus::NeedsAnswers => "needs_answers",
            SessionStatus::AwaitingApproval => "awaiting_approval",
            SessionStatus::Approved => "approved",
            SessionStatus::Applied => "applied",
            SessionStatus::Rejected => "rejected",
            SessionStatus::Failed => "failed",
        }
    }
}

impl fmt::Display for SessionStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for SessionStatus {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::ALL
            .into_iter()
            .find(|v| v.as_str() == s)
            .ok_or_else(|| format!("unknown session status {s:?}"))
    }
}

/// Input for `PlannerService::start_session`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NewSession {
    pub company: CompanyId,
    pub requested_by: PlannerActor,
    /// What the owner wants, in their words. Treated as untrusted data.
    pub objective: String,
    /// Extra material for this session (a brief, repository notes), in
    /// addition to what the company view supplies. Untrusted data.
    #[serde(default)]
    pub context: Vec<ContextDocument>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Answer {
    /// Key of an open question of the latest plan.
    pub question: String,
    pub answer: String,
}

/// Input for `PlannerService::revise`: what the next revision must take into account.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RevisionInput {
    pub by: PlannerActor,
    #[serde(default)]
    pub feedback: Option<String>,
    #[serde(default)]
    pub answers: Vec<Answer>,
    /// Ask for the latest revision's critique findings to be addressed.
    #[serde(default)]
    pub address_critique: bool,
}

/// What produced a revision.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Producer {
    /// The first draft for the objective.
    InitialDraft { requested_by: PlannerActor },
    /// A redraft after feedback, answers or critique findings.
    Revision {
        by: PlannerActor,
        feedback: Option<String>,
        /// Keys of the questions answered for this revision.
        answered: Vec<String>,
        addressed_critique: bool,
    },
}

/// One accepted version of the plan, in full.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Revision {
    /// 1-based.
    pub number: u32,
    pub plan: Plan,
    pub critique: CritiqueOutcome,
    pub produced_by: Producer,
    /// Model id the provider reported for the accepted output.
    pub model: Option<String>,
    /// Model calls it took to get a valid plan (1 = first try).
    pub attempts: u32,
    /// Validation warnings for the reviewer.
    pub warnings: Vec<ValidationIssue>,
    /// What was left out of the model's context to fit the budget.
    pub notes: Vec<String>,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Decision {
    Approved,
    Rejected,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApprovalRecord {
    pub decision: Decision,
    pub by: PlannerActor,
    pub at: DateTime<Utc>,
    /// The revision the decision is about (sessions; 0 for replans).
    pub revision: u32,
    /// Whether the owner's approval was required when the decision was made.
    pub owner_approval_required: bool,
    #[serde(default)]
    pub reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlanningSession {
    pub id: PlanSessionId,
    pub company: CompanyId,
    pub requested_by: PlannerActor,
    pub objective: String,
    pub status: SessionStatus,
    /// Why the session is `Failed`.
    pub failure_reason: Option<String>,
    /// Oldest first.
    pub revisions: Vec<Revision>,
    /// Every answer the owner has given, by question key.
    pub answers: BTreeMap<String, String>,
    /// Session-specific context supplied at the start.
    pub context: Vec<ContextDocument>,
    /// The revision input being worked on while `Drafting`.
    pub pending_input: Option<RevisionInput>,
    pub approval: Option<ApprovalRecord>,
    /// The project created by applying the plan.
    pub project: Option<ProjectId>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl PlanningSession {
    pub fn latest(&self) -> Option<&Revision> {
        self.revisions.last()
    }

    pub fn revision(&self, number: u32) -> Option<&Revision> {
        self.revisions.iter().find(|r| r.number == number)
    }

    /// The revision that was approved, once there is one.
    pub fn approved_revision(&self) -> Option<&Revision> {
        let approval = self.approval.as_ref()?;
        if approval.decision != Decision::Approved {
            return None;
        }
        self.revision(approval.revision)
    }
}

/// What applying a session's plan created.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApplyReport {
    pub session: PlanSessionId,
    pub project: ProjectId,
    /// Milestone key -> the sink's milestone id.
    pub milestones: BTreeMap<String, String>,
    /// Task key -> created task.
    pub tasks: BTreeMap<String, TaskId>,
    /// Entities this call created through the sink.
    pub created_now: usize,
    /// Entities found already created by an earlier, interrupted call.
    pub reused: usize,
    /// True when the session had been applied completely before this call
    /// and the sink was not touched.
    pub already_applied: bool,
}
