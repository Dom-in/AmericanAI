//! [`Recruiter`]: evaluates recruitment requests and executes approved proposals.

use super::policy::{
    Denial, approval_requirement, check_approver, check_authority, check_capacity,
    check_tools_allowed, resolve_manager,
};
use super::skill_match::{SkillMatch, match_skills};
use super::{
    ApprovalRequirement, Approver, RecruitmentDecision, RecruitmentProposal, RecruitmentRequest,
};
use crate::error::{OrgError, OrgResult};
use crate::model::{
    Employee, EmployeeProfile, EmployeeSummary, NewEmployee, RoleKind, required_text,
};
use crate::rules::CompanyContext;
use crate::service::OrgService;
use crate::service::internals::{hire_in, hired_payload, load_context, set_head_in};
use crate::templates::persona_name;
use aai_core::EventKind;
use aai_core::id::EmployeeId;
use serde_json::json;

/// The recruitment engine of one [`OrgService`]. Cheap to clone.
#[derive(Clone)]
pub struct Recruiter {
    org: OrgService,
}

/// The requester must be an employee of the company the request targets.
fn requester_of(ctx: &CompanyContext, id: Option<EmployeeId>) -> OrgResult<Option<&Employee>> {
    match id {
        None => Ok(None),
        Some(id) => ctx.roster.get(id).map(Some).ok_or_else(|| {
            OrgError::Invalid(format!(
                "requester {id} is not an employee of company \"{}\"",
                ctx.company.name
            ))
        }),
    }
}

fn denied(d: Denial) -> RecruitmentDecision {
    RecruitmentDecision::Denied {
        code: d.code,
        reason: d.reason,
    }
}

/// The best existing employee who could do the job instead of a new hire.
///
/// Candidates are employees of the same kind as requested who are idle
/// (`available`) - which excludes retired, suspended and busy employees - and
/// are not the requester. They must cover every required skill
/// ([`SkillMatch::covers_requirements`]). The highest score wins; ties go to
/// someone already in the requested department, then to the longest-serving.
fn find_existing<'a>(
    ctx: &'a CompanyContext,
    request: &RecruitmentRequest,
    profile: &EmployeeProfile,
) -> Option<(&'a Employee, SkillMatch)> {
    let mut best: Option<(&Employee, SkillMatch)> = None;
    for e in ctx.roster.employed() {
        if Some(e.id) == request.requested_by
            || e.role_kind != request.role_kind
            || !e.status.has_capacity()
        {
            continue;
        }
        let m = match_skills(&profile.skills, &e.profile.skills);
        if !m.covers_requirements() {
            continue;
        }
        let better = match &best {
            None => true,
            Some((current, current_match)) => {
                let in_dept = |x: &Employee| {
                    request.department_id.is_some() && x.department_id == request.department_id
                };
                m.score > current_match.score
                    || (m.score == current_match.score && in_dept(e) && !in_dept(current))
            }
        };
        if better {
            best = Some((e, m));
        }
    }
    best
}

/// Evaluate a request against a snapshot. Pure: no I/O, no model.
///
/// Malformed requests (blank title, unknown requester or department, invalid
/// skills, missing justification) are errors; everything policy-related is a
/// [`RecruitmentDecision`].
pub(crate) fn evaluate_in(
    ctx: &CompanyContext,
    request: RecruitmentRequest,
) -> OrgResult<RecruitmentDecision> {
    let title = required_text("title", &request.title)?;
    let requester = requester_of(ctx, request.requested_by)?;
    if requester.is_some() && request.justification.trim().is_empty() {
        return Err(OrgError::Invalid(
            "a recruitment request from an employee needs a justification".into(),
        ));
    }
    if let Some(department) = request.department_id {
        ctx.department(department)?;
    }
    let name = match request.name.as_deref().map(str::trim) {
        Some(name) if !name.is_empty() => name.to_string(),
        _ => persona_name(ctx.roster.all().len()),
    };
    let profile = EmployeeProfile {
        personality: request.personality.clone(),
        skills: request.required_skills.clone(),
        responsibilities: request.responsibilities.clone(),
        tool_permissions: request.tool_permissions.clone(),
        model_policy: request.model_policy.clone(),
        decision_authority: request.decision_authority,
        // Whoever hires cannot make an employee who asks less than they do.
        approval_policy: match (
            request.approval_policy,
            requester.and_then(|r| r.profile.approval_policy),
        ) {
            (Some(job), Some(boss)) => Some(job.stricter(boss)),
            (job, boss) => job.or(boss),
        },
        dotted_line_departments: Vec::new(),
        avatar: String::new(),
    }
    .sanitized(&name)?;

    if let Err(d) = check_authority(ctx, requester, request.role_kind, request.department_id) {
        return Ok(denied(d));
    }
    if let Err(d) = check_tools_allowed(ctx, &profile) {
        return Ok(denied(d));
    }
    if !request.allow_duplicate
        && request.role_kind != RoleKind::Ceo
        && let Some((employee, skill_match)) = find_existing(ctx, &request, &profile)
    {
        return Ok(RecruitmentDecision::UseExisting {
            employee: EmployeeSummary::of(employee, ctx.department_name(employee.department_id)),
            match_score: skill_match.score,
            skill_match,
        });
    }
    if let Err(d) = check_capacity(ctx, request.department_id) {
        return Ok(denied(d));
    }

    let (approval, approval_reasons) = approval_requirement(ctx, requester, &profile);
    let proposal = RecruitmentProposal {
        company_id: ctx.company.id,
        requested_by: request.requested_by,
        name,
        title,
        role_kind: request.role_kind,
        department_id: request.department_id,
        manager_id: resolve_manager(ctx, requester, request.role_kind, request.department_id),
        description: request.description.trim().to_string(),
        profile,
        justification: request.justification.trim().to_string(),
        approval,
        approval_reasons,
        created_at: crate::now(),
    };
    Ok(match approval {
        ApprovalRequirement::None => RecruitmentDecision::Approved { proposal },
        ApprovalRequirement::Management | ApprovalRequirement::Owner => {
            RecruitmentDecision::NeedsApproval { proposal }
        }
    })
}

impl Recruiter {
    pub fn new(org: OrgService) -> Self {
        Self { org }
    }

    /// Decide what should happen to a recruitment request. Nothing is written.
    ///
    /// In order: authority and tool-ceiling checks (`Denied`), reuse of an
    /// existing idle employee who covers the skills (`UseExisting`), headcount
    /// limits (`Denied`), then `NeedsApproval` or `Approved` with a proposal.
    pub async fn evaluate(&self, request: RecruitmentRequest) -> OrgResult<RecruitmentDecision> {
        let mut conn = self.org.conn().await?;
        let ctx = load_context(&mut conn, request.company_id).await?;
        drop(conn);
        evaluate_in(&ctx, request)
    }

    /// Hire the employee described by `proposal`.
    ///
    /// Every rule is re-checked against the current state of the company and
    /// the approval requirement is recomputed from the proposal's content, so
    /// neither a stale nor a modified proposal can get past policy:
    ///
    /// * a proposal with no requesting employee is an owner request -> `Approver::Owner` only;
    /// * no approval needed (employee request) -> `approved_by` may be `None`;
    /// * management approval -> `Approver::Owner`, or an active employee above
    ///   the requester with `high` decision authority;
    /// * owner approval (permission escalation, `always_ask`) -> `Approver::Owner` only.
    ///
    /// Without a sufficient approver the call fails with
    /// [`OrgError::ApprovalRequired`] / [`OrgError::PermissionDenied`] and nothing is written.
    ///
    /// The new employee reports to the department head (else the requester,
    /// else the CEO) and becomes head of their department if it has none and
    /// they are a director or manager. An `EmployeeHired` event records who
    /// requested and who approved the hire, and why.
    pub async fn execute(
        &self,
        proposal: &RecruitmentProposal,
        approved_by: Option<Approver>,
    ) -> OrgResult<Employee> {
        let mut tx = self.org.begin().await?;
        let mut ctx = load_context(&mut tx, proposal.company_id).await?;
        let requester = requester_of(&ctx, proposal.requested_by)?;
        if let Some(department) = proposal.department_id {
            ctx.department(department)?;
        }
        if requester.is_some() && proposal.justification.trim().is_empty() {
            return Err(OrgError::Invalid(
                "a recruitment proposal from an employee needs a justification".into(),
            ));
        }
        let profile = proposal.profile.clone().sanitized(&proposal.name)?;

        check_authority(&ctx, requester, proposal.role_kind, proposal.department_id)
            .map_err(Denial::into_error)?;
        check_tools_allowed(&ctx, &profile).map_err(Denial::into_error)?;
        check_capacity(&ctx, proposal.department_id).map_err(Denial::into_error)?;
        let (requirement, reasons) = approval_requirement(&ctx, requester, &profile);
        check_approver(&ctx, requirement, &reasons, requester, approved_by)?;

        let manager_id =
            resolve_manager(&ctx, requester, proposal.role_kind, proposal.department_id);
        let requester_name = requester.map(|r| r.name.clone());
        let approver_name = match approved_by {
            Some(Approver::Owner) => Some("the owner".to_string()),
            Some(Approver::Employee(id)) => ctx.roster.get(id).map(|a| a.name.clone()),
            None => None,
        };

        let employee = hire_in(
            &mut tx,
            &mut ctx,
            NewEmployee {
                company_id: proposal.company_id,
                department_id: proposal.department_id,
                manager_id,
                name: proposal.name.clone(),
                title: proposal.title.clone(),
                role_kind: proposal.role_kind,
                description: proposal.description.clone(),
                profile,
            },
        )
        .await?;

        let mut became_head = false;
        if let Some(department) = proposal.department_id
            && employee.role_kind.can_manage()
            && ctx.department(department)?.head_id.is_none()
        {
            set_head_in(&mut tx, &mut ctx, department, Some(employee.id)).await?;
            became_head = true;
        }
        tx.commit().await?;

        let mut summary = match ctx.department_name(employee.department_id) {
            Some(dept) => format!(
                "Recruited {} as {} in {dept}",
                employee.name, employee.title
            ),
            None => format!("Recruited {} as {}", employee.name, employee.title),
        };
        match &requester_name {
            Some(name) => summary.push_str(&format!(" (requested by {name}")),
            None => summary.push_str(" (requested by the owner"),
        }
        match &approver_name {
            Some(name) => summary.push_str(&format!(", approved by {name})")),
            None => summary.push_str(", no approval required)"),
        }
        let mut payload = hired_payload(&employee);
        payload["recruitment"] = json!({
            "requested_by": proposal.requested_by,
            "approved_by": approved_by,
            "approval_required": requirement,
            "approval_reasons": reasons,
            "justification": proposal.justification,
            "became_department_head": became_head,
            "tool_permissions": employee.profile.tool_permissions,
        });
        self.org.emit(EventKind::EmployeeHired, summary, payload);
        Ok(employee)
    }

    /// Convenience for callers that want the decision and, when it is
    /// `Approved`, the hire in one step. Returns the decision, plus the new
    /// employee if one was hired. Pass `Some(Approver::Owner)` when the owner
    /// is the one asking; `None` for requests made by employees.
    pub async fn evaluate_and_hire(
        &self,
        request: RecruitmentRequest,
        approved_by: Option<Approver>,
    ) -> OrgResult<(RecruitmentDecision, Option<Employee>)> {
        let decision = self.evaluate(request).await?;
        let hired = match &decision {
            RecruitmentDecision::Approved { proposal } => {
                Some(self.execute(proposal, approved_by).await?)
            }
            _ => None,
        };
        Ok((decision, hired))
    }
}
