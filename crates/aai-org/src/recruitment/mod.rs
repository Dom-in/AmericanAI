//! Recruitment engine: decides whether a requested hire is allowed.
//!
//! A model may *propose* a role; this module decides what happens. It is
//! deterministic and depends on no model: the same request against the same
//! company always yields the same [`RecruitmentDecision`].
//!
//! Flow: [`Recruiter::evaluate`] turns a [`RecruitmentRequest`] into a decision.
//! `Approved` and `NeedsApproval` carry a [`RecruitmentProposal`], which
//! [`Recruiter::execute`] turns into an employee. `execute` re-checks every rule
//! against the current state and recomputes the approval requirement from the
//! proposal's content, so editing a proposal (or replaying a stale one) cannot
//! bypass policy.

mod engine;
mod policy;
mod skill_match;

pub use engine::Recruiter;
pub use skill_match::{SkillMatch, USE_EXISTING_MIN_SCORE, match_skills};

use crate::model::{EmployeeProfile, EmployeeSummary, ModelPolicy, Personality, RoleKind, Skill};
use aai_core::id::{CompanyId, DepartmentId, EmployeeId};
use aai_core::{ApprovalPolicy, RiskLevel};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

fn lowest_authority() -> RiskLevel {
    RiskLevel::Low
}

/// A request to add someone to the company.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RecruitmentRequest {
    pub company_id: CompanyId,
    /// The employee asking for the hire; `None` when the human owner asks directly.
    #[serde(default)]
    pub requested_by: Option<EmployeeId>,
    pub title: String,
    /// Name for the new employee; a persona name is assigned when omitted.
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub role_kind: RoleKind,
    #[serde(default)]
    pub department_id: Option<DepartmentId>,
    #[serde(default)]
    pub description: String,
    /// Skills the role needs. Used both to look for an existing employee who
    /// already covers them and as the new employee's skill set.
    #[serde(default)]
    pub required_skills: Vec<Skill>,
    #[serde(default)]
    pub responsibilities: Vec<String>,
    /// Tools the new employee should be allowed to use.
    #[serde(default)]
    pub tool_permissions: Vec<String>,
    #[serde(default)]
    pub personality: Personality,
    #[serde(default)]
    pub model_policy: ModelPolicy,
    /// Highest risk level the new employee may approve.
    #[serde(default = "lowest_authority")]
    pub decision_authority: RiskLevel,
    /// When the new employee asks a person, if the job is stricter than the company.
    #[serde(default)]
    pub approval_policy: Option<ApprovalPolicy>,
    /// Why the hire is needed. Mandatory when an employee makes the request.
    #[serde(default)]
    pub justification: String,
    /// Hire even if an existing employee already covers the required skills
    /// (e.g. to add capacity). Skips the "use existing" check only; every
    /// limit and approval rule still applies.
    #[serde(default)]
    pub allow_duplicate: bool,
}

impl RecruitmentRequest {
    /// A specialist request with empty details, to be filled in by the caller.
    pub fn new(
        company_id: CompanyId,
        requested_by: Option<EmployeeId>,
        title: impl Into<String>,
    ) -> Self {
        Self {
            company_id,
            requested_by,
            title: title.into(),
            name: None,
            role_kind: RoleKind::Specialist,
            department_id: None,
            description: String::new(),
            required_skills: Vec::new(),
            responsibilities: Vec::new(),
            tool_permissions: Vec::new(),
            personality: Personality::default(),
            model_policy: ModelPolicy::default(),
            decision_authority: RiskLevel::Low,
            approval_policy: None,
            justification: String::new(),
            allow_duplicate: false,
        }
    }
}

/// Who has to say yes before a proposal may be executed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalRequirement {
    /// No approval beyond the request itself.
    None,
    /// The owner, or a manager above the requester with `high` decision authority.
    Management,
    /// Only the human owner (permission escalations, or an `always_ask` company).
    Owner,
}

/// Who approved the execution of a proposal.
///
/// `Owner` must only ever be passed by code handling a real action of the
/// human user (e.g. a click in the desktop UI), never on behalf of an agent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Approver {
    Owner,
    Employee(EmployeeId),
}

/// A concrete, validated hire waiting to be executed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RecruitmentProposal {
    pub company_id: CompanyId,
    pub requested_by: Option<EmployeeId>,
    pub name: String,
    pub title: String,
    pub role_kind: RoleKind,
    pub department_id: Option<DepartmentId>,
    /// Who the hire would report to, as resolved at evaluation time
    /// (informational: resolved again at execution).
    pub manager_id: Option<EmployeeId>,
    pub description: String,
    pub profile: EmployeeProfile,
    pub justification: String,
    /// Approval needed, as determined at evaluation time (informational:
    /// recomputed at execution, so changing it has no effect).
    pub approval: ApprovalRequirement,
    /// Human-readable reasons for `approval`.
    pub approval_reasons: Vec<String>,
    pub created_at: DateTime<Utc>,
}

/// Machine-readable reason for a denial.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DenialCode {
    /// The requester is retired or suspended.
    RequesterInactive,
    /// Specialists cannot recruit.
    RequesterNotAuthorized,
    /// Directors and managers recruit only into their own department tree.
    OutsideRequesterDepartment,
    /// The requested role is not below the requester's own rank.
    RoleTooSenior,
    /// The company already has a CEO.
    CeoExists,
    /// `max_employees` reached.
    CompanyAtCapacity,
    /// `max_employees_per_department` reached.
    DepartmentAtCapacity,
    /// A requested tool is not in the company's `allowed_tools`.
    ToolNotAllowed,
}

/// Outcome of evaluating a [`RecruitmentRequest`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "decision", rename_all = "snake_case")]
pub enum RecruitmentDecision {
    /// Someone already employed covers the required skills and is free:
    /// assign the work to them instead of hiring.
    UseExisting {
        employee: EmployeeSummary,
        match_score: f64,
        skill_match: SkillMatch,
    },
    /// Policy or authority forbids the hire.
    Denied { code: DenialCode, reason: String },
    /// Allowed, but someone must approve before [`Recruiter::execute`] will run it.
    NeedsApproval { proposal: RecruitmentProposal },
    /// Allowed without further approval. An employee's proposal may be executed
    /// right away; the owner's own proposal is executed with `Approver::Owner`.
    Approved { proposal: RecruitmentProposal },
}
