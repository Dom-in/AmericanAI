//! "Chief of staff" proposals: the assistant drafts improvements for the
//! owner (hire an employee, change an employee's instructions, add an
//! automation, raise a budget) and the owner decides. An employee that
//! finished a task may suggest the next one the same way ([`suggest`]).
//!
//! Proposals never apply themselves. Accepting one needs a human actor (an
//! [`aai_security::Actor::Human`], which only a verified session can
//! produce) with a role that runs the company, and returns the typed
//! [`StaffAction`] for the app to carry out through its normal permissioned
//! paths; the app then records what happened with
//! [`crate::Assistant::record_staff_outcome`]. Creation is rate-limited per
//! company ([`StaffLimits`]) and the same change cannot be pending twice, so
//! a loop that keeps drafting cannot flood the owner. Pending proposals
//! expire.
//!
//! A reason drafted by a model is untrusted text (`reason_source` =
//! `model`); [`StaffProposal::reason_for_model`] fences it.

mod review;
mod service;
mod store;
pub mod suggest;
mod validate;

pub use review::{REVIEW_TOOLS, StaffReview};
pub(crate) use store::StaffStore as StaffStoreHandle;
pub use suggest::{
    MAX_SUGGESTIONS_PER_DAY, SUGGESTION_MAX_TOKENS, SuggestionCheck, SuggestionCheckId,
    SuggestionClaim, SuggestionOutcome, SuggestionSettings,
};

use crate::model::{local_id, str_enum};
use crate::routing::{ReasonSource, fence_reason};
use aai_core::id::{CompanyId, EmployeeId, TaskId};
use aai_org::RoleKind;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::fmt;
use std::str::FromStr;
use std::time::Duration;

local_id!(
    /// A chief-of-staff proposal.
    StaffProposalId,
);

str_enum!(
    /// What a proposal would change.
    StaffProposalKind {
        HireEmployee => "hire_employee",
        ChangeInstructions => "change_instructions",
        AddAutomation => "add_automation",
        RaiseBudget => "raise_budget",
        AddTask => "add_task",
    }
);

str_enum!(
    /// Where a proposal stands. Only `pending` ones can be decided.
    StaffProposalStatus {
        Pending => "pending",
        Accepted => "accepted",
        Rejected => "rejected",
        Expired => "expired",
    }
);

str_enum!(
    /// Who drafted a proposal.
    StaffDrafter {
        Assistant => "assistant",
        Owner => "owner",
        System => "system",
        Employee => "employee",
    }
);

str_enum!(
    /// What happened when the app carried out an accepted proposal.
    ApplyResult { Applied => "applied", Failed => "failed" }
);

/// The change a proposal describes, typed for the app to carry out through
/// its own permissioned commands (hire, update employee, create
/// automation, update company). Nothing here is executed by this crate.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum StaffAction {
    /// Hire someone (app: `OrgService::hire_employee`).
    HireEmployee {
        company_id: CompanyId,
        name: String,
        title: String,
        role_kind: RoleKind,
        /// The new employee's instructions (`Employee::description`).
        description: String,
        manager_id: Option<EmployeeId>,
    },
    /// Replace an employee's instructions (app: `update_employee` with an
    /// `EmployeePatch { description }`). `current_description` is the
    /// text when the proposal was drafted, so the UI can show a diff and
    /// the app can refuse if it changed since.
    ChangeInstructions {
        company_id: CompanyId,
        employee_id: EmployeeId,
        employee_name: String,
        current_description: String,
        new_description: String,
    },
    /// Add a recurring automation that creates a task (app: the
    /// automation engine; it validates `schedule`).
    AddAutomation {
        company_id: CompanyId,
        /// Who the created tasks go to; `None` for the company's lead.
        employee_id: Option<EmployeeId>,
        name: String,
        /// When it runs, in the owner's words ("every weekday at 9:00") or cron.
        schedule: String,
        task_title: String,
        task_description: String,
    },
    /// Raise the company's monthly budget (app: `update_company`).
    RaiseBudget {
        company_id: CompanyId,
        /// The cap when the proposal was drafted.
        current_monthly_usd: Option<f64>,
        new_monthly_usd: f64,
    },
    /// Add a follow-up task an employee suggested (app: the task engine,
    /// as an unstarted backlog task). The two names come from the records.
    AddTask {
        company_id: CompanyId,
        /// Who suggested it, and who it is meant for.
        employee_id: EmployeeId,
        employee_name: String,
        /// The finished task it follows from.
        after_task_id: TaskId,
        after_task_title: String,
        title: String,
        description: String,
    },
}

impl StaffAction {
    pub fn kind(&self) -> StaffProposalKind {
        match self {
            Self::HireEmployee { .. } => StaffProposalKind::HireEmployee,
            Self::ChangeInstructions { .. } => StaffProposalKind::ChangeInstructions,
            Self::AddAutomation { .. } => StaffProposalKind::AddAutomation,
            Self::RaiseBudget { .. } => StaffProposalKind::RaiseBudget,
            Self::AddTask { .. } => StaffProposalKind::AddTask,
        }
    }

    pub fn company_id(&self) -> CompanyId {
        match self {
            Self::HireEmployee { company_id, .. }
            | Self::ChangeInstructions { company_id, .. }
            | Self::AddAutomation { company_id, .. }
            | Self::RaiseBudget { company_id, .. }
            | Self::AddTask { company_id, .. } => *company_id,
        }
    }
}

/// A proposal to draft.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StaffDraft {
    pub action: StaffAction,
    /// Why, in one or two sentences.
    pub reason: String,
    pub reason_source: ReasonSource,
    pub drafted_by: StaffDrafter,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StaffProposal {
    pub id: StaffProposalId,
    pub company_id: CompanyId,
    pub kind: StaffProposalKind,
    /// One line written by code from the validated action.
    pub summary: String,
    pub action: StaffAction,
    /// Untrusted when `reason_source` is `model`.
    pub reason: String,
    pub reason_source: ReasonSource,
    pub drafted_by: StaffDrafter,
    pub status: StaffProposalStatus,
    pub created_at: DateTime<Utc>,
    pub expires_at: DateTime<Utc>,
    pub decided_at: Option<DateTime<Utc>>,
    /// The user id of the human who accepted or rejected it.
    pub decided_by_user: Option<String>,
    pub decision_note: Option<String>,
    pub applied_at: Option<DateTime<Utc>>,
    pub apply_result: Option<ApplyResult>,
    pub apply_note: Option<String>,
}

impl StaffProposal {
    /// The reason as it may be shown to a model: always fenced.
    pub fn reason_for_model(&self) -> String {
        fence_reason(&self.reason)
    }
}

/// An accepted proposal and the action the app must now carry out.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AcceptedStaffProposal {
    pub proposal: StaffProposal,
    pub action: StaffAction,
}

/// Which proposals to list.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StaffFilter {
    pub status: Option<StaffProposalStatus>,
    pub company: Option<CompanyId>,
    /// At most this many, newest first (1..=500; 0 means 100).
    pub limit: u32,
}

/// Limits on drafting, so nothing can flood the owner with proposals.
#[derive(Debug, Clone)]
pub struct StaffLimits {
    /// Pending proposals per company; further drafts are refused.
    pub max_pending_per_company: u32,
    /// Proposals drafted per company in a rolling day, whatever became of them.
    pub max_drafts_per_company_per_day: u32,
    /// How long a proposal waits before it expires.
    pub ttl: Duration,
    /// Proposals one review may draft.
    pub max_per_review: usize,
    /// Model reviews per company in a rolling day.
    pub max_reviews_per_company_per_day: u32,
    /// Output tokens allowed for a review.
    pub review_max_tokens: u32,
    /// Employees' suggested tasks are counted apart from the proposals
    /// above: how many may wait per company, and be made in a rolling day.
    pub max_waiting_suggestions_per_company: u32,
    pub max_suggestions_per_company_per_day: u32,
}

impl Default for StaffLimits {
    fn default() -> Self {
        Self {
            max_pending_per_company: 3,
            max_drafts_per_company_per_day: 6,
            ttl: Duration::from_secs(7 * 24 * 3600),
            max_per_review: 2,
            max_reviews_per_company_per_day: 2,
            review_max_tokens: 1_500,
            max_waiting_suggestions_per_company: 3,
            max_suggestions_per_company_per_day: MAX_SUGGESTIONS_PER_DAY,
        }
    }
}
