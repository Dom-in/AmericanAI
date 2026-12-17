//! The pure rules of recruitment: authority, limits, approval, reporting line.
//!
//! Everything here is a function of a [`CompanyContext`] snapshot, shared by
//! evaluation and execution so the two can never disagree.

use super::{ApprovalRequirement, Approver, DenialCode};
use crate::error::{OrgError, OrgResult};
use crate::hierarchy::department_subtree;
use crate::model::{Employee, EmployeeProfile, EmploymentStatus, RoleKind};
use crate::rules::CompanyContext;
use crate::tools;
use aai_core::id::{DepartmentId, EmployeeId};
use aai_core::{ApprovalPolicy, RiskLevel};

/// A refusal with its machine-readable code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Denial {
    pub code: DenialCode,
    pub reason: String,
}

impl Denial {
    fn new(code: DenialCode, reason: String) -> Self {
        Self { code, reason }
    }

    /// The error to raise when a denial is hit while executing a proposal.
    pub fn into_error(self) -> OrgError {
        match self.code {
            DenialCode::CompanyAtCapacity | DenialCode::DepartmentAtCapacity => {
                OrgError::PolicyLimit(self.reason)
            }
            _ => OrgError::PermissionDenied(self.reason),
        }
    }
}

/// May `requester` ask for a `role` in `department` at all?
///
/// * The owner (`None`) may request anything except a second CEO.
/// * Only a CEO, director or manager may recruit, and only while active.
/// * The requested role must rank strictly below the requester.
/// * Directors and managers recruit only into their own department or its
///   sub-departments; the CEO recruits anywhere.
pub(crate) fn check_authority(
    ctx: &CompanyContext,
    requester: Option<&Employee>,
    role: RoleKind,
    department: Option<DepartmentId>,
) -> Result<(), Denial> {
    if role == RoleKind::Ceo
        && let Some(ceo) = ctx.roster.ceo()
    {
        return Err(Denial::new(
            DenialCode::CeoExists,
            format!(
                "\"{}\" already has a CEO ({}); nobody can recruit another",
                ctx.company.name, ceo.name
            ),
        ));
    }
    let Some(requester) = requester else {
        return Ok(());
    };

    if matches!(
        requester.status,
        EmploymentStatus::Retired | EmploymentStatus::Suspended
    ) {
        return Err(Denial::new(
            DenialCode::RequesterInactive,
            format!(
                "{} is {} and cannot recruit",
                requester.name, requester.status
            ),
        ));
    }
    if !requester.role_kind.can_manage() {
        return Err(Denial::new(
            DenialCode::RequesterNotAuthorized,
            format!(
                "{} is a {}; only the CEO, directors and managers may recruit",
                requester.name, requester.role_kind
            ),
        ));
    }
    if role.rank() >= requester.role_kind.rank() {
        return Err(Denial::new(
            DenialCode::RoleTooSenior,
            format!(
                "a {} cannot recruit a {role}; only roles below their own",
                requester.role_kind
            ),
        ));
    }
    if requester.role_kind != RoleKind::Ceo {
        let own = requester.department_id;
        let inside = match (own, department) {
            (Some(own), Some(target)) => {
                department_subtree(&ctx.departments, own).contains(&target)
            }
            _ => false,
        };
        if !inside {
            let own_name = ctx
                .department_name(own)
                .unwrap_or_else(|| "no department".to_string());
            let target_name = ctx
                .department_name(department)
                .unwrap_or_else(|| "no department".to_string());
            return Err(Denial::new(
                DenialCode::OutsideRequesterDepartment,
                format!(
                    "{} ({} in {own_name}) may only recruit into their own department or its sub-departments, \
                     not into {target_name}",
                    requester.name, requester.role_kind
                ),
            ));
        }
    }
    Ok(())
}

/// Company policy is a hard ceiling on tools: not even the owner's approval
/// lifts it (the owner changes the policy instead).
pub(crate) fn check_tools_allowed(
    ctx: &CompanyContext,
    profile: &EmployeeProfile,
) -> Result<(), Denial> {
    let forbidden =
        tools::missing_from(&profile.tool_permissions, &ctx.company.policy.allowed_tools);
    if forbidden.is_empty() {
        return Ok(());
    }
    Err(Denial::new(
        DenialCode::ToolNotAllowed,
        format!(
            "company policy of \"{}\" does not allow these tools: {}",
            ctx.company.name,
            forbidden.join(", ")
        ),
    ))
}

/// Is there room for one more employee, in the company and in `department`?
pub(crate) fn check_capacity(
    ctx: &CompanyContext,
    department: Option<DepartmentId>,
) -> Result<(), Denial> {
    let policy = &ctx.company.policy;
    if ctx.roster.headcount() >= policy.max_employees as usize {
        return Err(Denial::new(
            DenialCode::CompanyAtCapacity,
            format!(
                "\"{}\" already has the maximum of {} employees",
                ctx.company.name, policy.max_employees
            ),
        ));
    }
    if let Some(department) = department
        && ctx.roster.department_headcount(department)
            >= policy.max_employees_per_department as usize
    {
        let name = ctx.department_name(Some(department)).unwrap_or_default();
        return Err(Denial::new(
            DenialCode::DepartmentAtCapacity,
            format!(
                "department \"{name}\" already has the maximum of {} employees",
                policy.max_employees_per_department
            ),
        ));
    }
    Ok(())
}

/// What approval does this hire need, and why?
///
/// The owner's own requests need no further approval (executing them takes the
/// owner flag, see [`check_approver`]). For an employee's request:
/// * company policy `recruitment_requires_approval` -> management approval;
/// * company approval policy `always_ask` -> owner approval;
/// * **escalation** - the new employee would get a tool the requester does not
///   hold, or more decision authority than the requester has -> owner approval.
///   An agent can therefore never hand out (or, through a recruit it controls,
///   obtain) permissions beyond its own without the human owner agreeing.
pub(crate) fn approval_requirement(
    ctx: &CompanyContext,
    requester: Option<&Employee>,
    profile: &EmployeeProfile,
) -> (ApprovalRequirement, Vec<String>) {
    let Some(requester) = requester else {
        return (ApprovalRequirement::None, Vec::new());
    };
    let mut level = ApprovalRequirement::None;
    let mut reasons = Vec::new();
    let policy = &ctx.company.policy;

    if policy.recruitment_requires_approval {
        level = level.max(ApprovalRequirement::Management);
        reasons.push("company policy requires approval for recruitment".to_string());
    }
    if policy.approval_policy == ApprovalPolicy::AlwaysAsk {
        level = level.max(ApprovalRequirement::Owner);
        reasons.push("the company's approval policy is to always ask the owner".to_string());
    }
    let escalated = tools::missing_from(
        &profile.tool_permissions,
        &requester.profile.tool_permissions,
    );
    if !escalated.is_empty() {
        level = level.max(ApprovalRequirement::Owner);
        reasons.push(format!(
            "grants tools the requester {} does not have: {}",
            requester.name,
            escalated.join(", ")
        ));
    }
    if profile.decision_authority > requester.profile.decision_authority {
        level = level.max(ApprovalRequirement::Owner);
        reasons.push(format!(
            "grants more decision authority than the requester {} has",
            requester.name
        ));
    }
    (level, reasons)
}

/// Check that `approver` satisfies `requirement`.
///
/// A proposal without a requesting employee claims to come from the owner, so
/// it is only executable with the explicit owner flag - otherwise an agent
/// could shed every authority check by simply omitting its own id.
pub(crate) fn check_approver(
    ctx: &CompanyContext,
    requirement: ApprovalRequirement,
    reasons: &[String],
    requester: Option<&Employee>,
    approver: Option<Approver>,
) -> OrgResult<()> {
    let why = reasons.join("; ");
    if requester.is_none() && approver != Some(Approver::Owner) {
        return Err(OrgError::PermissionDenied(
            "a recruitment proposal without a requesting employee is an owner request and can only be executed \
             by the owner"
                .into(),
        ));
    }
    match (requirement, approver) {
        (_, Some(Approver::Owner)) => Ok(()),
        (ApprovalRequirement::None, None) => Ok(()),
        (ApprovalRequirement::None, Some(Approver::Employee(id))) => ctx.employee(id).map(|_| ()),
        (ApprovalRequirement::Management, None) => Err(OrgError::ApprovalRequired(format!(
            "this hire needs approval before it can proceed: {why}"
        ))),
        (ApprovalRequirement::Owner, None) => Err(OrgError::ApprovalRequired(format!(
            "this hire needs the owner's approval: {why}"
        ))),
        (ApprovalRequirement::Owner, Some(Approver::Employee(_))) => Err(
            OrgError::PermissionDenied(format!("only the owner can approve this hire: {why}")),
        ),
        (ApprovalRequirement::Management, Some(Approver::Employee(id))) => {
            let approver = ctx.employee(id)?;
            let denied = |what: &str| {
                Err(OrgError::PermissionDenied(format!(
                    "{} {what}",
                    approver.name
                )))
            };
            if matches!(
                approver.status,
                EmploymentStatus::Retired | EmploymentStatus::Suspended
            ) {
                return denied("is not active and cannot approve hires");
            }
            if requester.is_some_and(|r| r.id == approver.id) {
                return denied("cannot approve their own recruitment request");
            }
            if approver.profile.decision_authority < RiskLevel::High {
                return denied("does not have the decision authority (high) to approve hires");
            }
            if requester.is_some_and(|r| !ctx.roster.is_above(approver.id, r.id)) {
                return denied("is not above the requester in the chain of command");
            }
            Ok(())
        }
    }
}

/// Who the new hire reports to: the head of their department (or of the
/// nearest parent department that has one), else the requester, else the CEO.
/// Candidates that could not validly manage the role are skipped.
pub(crate) fn resolve_manager(
    ctx: &CompanyContext,
    requester: Option<&Employee>,
    role: RoleKind,
    department: Option<DepartmentId>,
) -> Option<EmployeeId> {
    if role == RoleKind::Ceo {
        return None;
    }
    let mut candidates: Vec<EmployeeId> = Vec::new();
    let mut cursor = department;
    let mut hops = 0;
    while let Some(id) = cursor {
        let Some(dept) = ctx.departments.iter().find(|d| d.id == id) else {
            break;
        };
        candidates.extend(dept.head_id);
        cursor = dept.parent_id;
        hops += 1;
        if hops > ctx.departments.len() {
            break; // corrupt parent links; do not loop forever
        }
    }
    candidates.extend(requester.map(|r| r.id));
    candidates.extend(ctx.roster.ceo().map(|c| c.id));
    candidates.into_iter().find(|id| {
        ctx.roster.get(*id).is_some_and(|m| {
            m.is_employed() && m.role_kind.can_manage() && m.role_kind.rank() >= role.rank()
        })
    })
}
