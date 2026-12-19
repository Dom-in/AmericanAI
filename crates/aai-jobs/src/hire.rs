//! Building (never applying) a hire from a job profile.
//!
//! [`hire_proposal`] turns a profile into a [`HireRequest`] - the same JSON
//! as `aai_org::RecruitmentRequest` - plus what the request cannot carry
//! (minimum tier, approval stance, withheld tools). Applying it is the app's
//! job, through aai-org's recruitment engine and only on a human's action:
//! see WIRING.md.

use crate::error::{JobsError, JobsResult};
use crate::org::{CompanyFacts, OrgDirectory};
use crate::profile::{JobProfile, JobSpec, PolicyFlag, policy_flags, validate_spec};
use crate::skill::JobSkill;
use crate::tier::MinTier;
use aai_core::id::{CompanyId, DepartmentId, EmployeeId};
use aai_core::{ApprovalPolicy, RiskLevel};
use serde::{Deserialize, Serialize};

/// Position of a hire from a profile: always a specialist (serialises as
/// `aai_org::RoleKind::Specialist` does).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HireRole {
    Specialist,
}

/// `aai_org::Personality`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HirePersonality {
    pub communication_style: String,
    pub traits: Vec<String>,
}

/// The fields of `aai_org::ModelPolicy` a profile sets (the rest default).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HireModelPolicy {
    pub preferred_tier: u8,
    pub requires_tools: bool,
    pub requires_vision: bool,
}

/// A recruitment request. Serialises to the JSON of
/// `aai_org::RecruitmentRequest`, so the app converts it with
/// `serde_json::from_value(serde_json::to_value(&request)?)`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HireRequest {
    pub company_id: CompanyId,
    pub requested_by: Option<EmployeeId>,
    pub title: String,
    pub name: Option<String>,
    pub role_kind: HireRole,
    pub department_id: Option<DepartmentId>,
    /// The employee's instructions ([`employee_instructions`]).
    pub description: String,
    pub required_skills: Vec<JobSkill>,
    pub responsibilities: Vec<String>,
    pub tool_permissions: Vec<String>,
    pub personality: HirePersonality,
    pub model_policy: HireModelPolicy,
    pub decision_authority: RiskLevel,
    pub justification: String,
    pub allow_duplicate: bool,
}

/// A hire built from a profile, waiting for the owner.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HireProposal {
    pub profile_id: String,
    pub profile_title: String,
    pub profile_version: i64,
    pub company_id: CompanyId,
    pub department_id: Option<DepartmentId>,
    /// The request for `aai_org::Recruiter::evaluate`. Its tools are the
    /// profile's tools minus [`Self::tools_withheld`].
    pub request: HireRequest,
    /// For aai-staffing: the least capable model this hire may run on.
    pub min_tier: MinTier,
    pub needs_vision: bool,
    /// The approval stance the profile asks for. Employees inherit the
    /// company's stance; where the app supports a per-employee stance, the
    /// stricter of the two applies.
    pub approval_policy: ApprovalPolicy,
    /// Work for this hire needs a recorded authorisation ([`crate::AuthorisationGate`]).
    pub requires_authorisation: bool,
    /// Profile tools the company's policy does not allow; left out of the request.
    pub tools_withheld: Vec<String>,
    /// Everything in the profile the company's policy does not allow.
    pub policy_flags: Vec<PolicyFlag>,
    /// Always true: a hire from a profile is applied only after the owner approves it.
    pub requires_owner_approval: bool,
}

/// Build a hire proposal for `profile` in `company` (and `department`).
///
/// Checks the profile again (it may have been built by hand) and drops the
/// tools the company's policy does not allow, listing them in
/// [`HireProposal::tools_withheld`] so the owner sees what is missing. Does
/// not check the department (see [`propose_hire`]) or capacity: the
/// recruitment engine does that when the request is evaluated.
pub fn hire_proposal(
    profile: &JobProfile,
    company: &CompanyFacts,
    department: Option<DepartmentId>,
) -> JobsResult<HireProposal> {
    let spec = validate_spec(profile.spec.clone())?;
    let flags = policy_flags(&spec, company);
    let (granted, withheld): (Vec<String>, Vec<String>) = spec
        .tools
        .iter()
        .cloned()
        .partition(|t| company.allows_tool(t));

    let request = HireRequest {
        company_id: company.id,
        requested_by: None,
        title: spec.title.clone(),
        name: None,
        role_kind: HireRole::Specialist,
        department_id: department,
        description: employee_instructions(&spec),
        required_skills: spec.skills.clone(),
        responsibilities: spec.duties.clone(),
        tool_permissions: granted,
        personality: HirePersonality {
            communication_style: "Clear, precise and evidence-based; says what is uncertain".into(),
            traits: vec!["careful".into(), "thorough".into()],
        },
        model_policy: HireModelPolicy {
            preferred_tier: spec.min_tier.preferred_tier(),
            requires_tools: true,
            requires_vision: spec.needs_vision,
        },
        decision_authority: RiskLevel::Low,
        justification: format!("Hire from the job profile \"{}\".", spec.title),
        allow_duplicate: false,
    };

    Ok(HireProposal {
        profile_id: profile.id.clone(),
        profile_title: spec.title.clone(),
        profile_version: profile.version,
        company_id: company.id,
        department_id: department,
        request,
        min_tier: spec.min_tier,
        needs_vision: spec.needs_vision,
        approval_policy: spec.approval_policy,
        requires_authorisation: spec.requires_authorisation,
        tools_withheld: withheld,
        policy_flags: flags,
        requires_owner_approval: true,
    })
}

/// [`hire_proposal`] with the company looked up through `org`, and the
/// department checked to belong to it.
pub async fn propose_hire<D: OrgDirectory>(
    org: &D,
    profile: &JobProfile,
    company: CompanyId,
    department: Option<DepartmentId>,
) -> JobsResult<HireProposal> {
    let Some(facts) = org.company(company).await? else {
        return Err(JobsError::NotFound(format!("no company with id {company}")));
    };
    if let Some(dept) = department {
        match org.department_company(dept).await? {
            None => return Err(JobsError::NotFound(format!("no department with id {dept}"))),
            Some(owner) if owner != company => {
                return Err(JobsError::Invalid(format!(
                    "department {dept} does not belong to \"{}\"",
                    facts.name
                )));
            }
            Some(_) => {}
        }
    }
    hire_proposal(profile, &facts, department)
}

impl HireProposal {
    /// Mark the proposal as coming from an employee (the CEO or a manager),
    /// with their reason. The owner still approves it.
    pub fn requested_by(mut self, employee: EmployeeId, justification: impl Into<String>) -> Self {
        self.request.requested_by = Some(employee);
        let why = justification.into();
        self.request.justification = format!(
            "{} Hire from the job profile \"{}\".",
            why.trim(),
            self.profile_title
        )
        .trim()
        .to_string();
        self
    }

    /// Give the new employee a name instead of a generated persona name.
    pub fn named(mut self, name: impl Into<String>) -> Self {
        self.request.name = Some(name.into());
        self
    }
}

/// The employee's instructions (`Employee::description`): summary, working
/// instructions and the deliverable format.
pub fn employee_instructions(spec: &JobSpec) -> String {
    format!(
        "You are the company's {}. {}\n\n{}\n\n## Deliverable\n{}",
        spec.title, spec.summary, spec.instructions, spec.deliverable
    )
}
