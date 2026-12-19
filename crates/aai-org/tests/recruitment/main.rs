//! Integration tests for the recruitment engine: every decision branch,
//! approval enforcement and the no-self-escalation rule.

#[path = "../common/mod.rs"]
mod common;

use aai_core::id::EmployeeId;
use aai_core::{ApprovalPolicy, CoreError, EventKind, RiskLevel};
use aai_org::{
    ApprovalRequirement, Approver, Company, CompanyPatch, CompanyPolicy, DenialCode, Department,
    Employee, EmploymentStatus, OrgError, Recruiter, RecruitmentDecision, RecruitmentProposal,
    RecruitmentRequest, RoleKind, Skill, tools,
};
use common::{Harness, new_employee, profile};

/// ```text
/// CEO (all tools, high authority)
/// |- Dev Director   [Development]  tools: fs.read fs.write git tests.run   authority: medium
/// |  |- Backend Manager [Backend, sub-department of Development]  tools: fs.read git
/// |  `- Rustacean (specialist, Rust 5 / SQL 3)  tools: fs.read git
/// `- QA Director    [Quality Assurance]  tools: fs.read tests.run   authority: high
/// ```
struct Fixture {
    h: Harness,
    recruiter: Recruiter,
    company: Company,
    dev: Department,
    backend: Department,
    qa: Department,
    ceo: Employee,
    dev_dir: Employee,
    backend_mgr: Employee,
    qa_dir: Employee,
    rustacean: Employee,
}

async fn fixture(policy: CompanyPolicy) -> Fixture {
    let h = Harness::new().await;
    let company = h.company("Acme", policy).await;
    let c = company.id;
    let dev = h.department(c, "Development").await;
    let backend = h.sub_department(c, dev.id, "Backend").await;
    let qa = h.department(c, "Quality Assurance").await;

    let hire =
        |name: &str, role, dept, manager, skills: &[(&str, u8)], tool_list: &[&str], authority| {
            let mut input = new_employee(c, name, role, dept, manager);
            input.profile = profile(skills, tool_list);
            input.profile.decision_authority = authority;
            h.org.hire_employee(input)
        };
    let ceo = hire(
        "Ceo",
        RoleKind::Ceo,
        None,
        None,
        &[("Strategy", 5)],
        tools::STANDARD,
        RiskLevel::High,
    )
    .await
    .unwrap();
    let dev_dir = hire(
        "Dev Director",
        RoleKind::Director,
        Some(dev.id),
        Some(ceo.id),
        &[("Software Architecture", 5)],
        &[
            tools::FS_READ,
            tools::FS_WRITE,
            tools::GIT,
            tools::TESTS_RUN,
        ],
        RiskLevel::Medium,
    )
    .await
    .unwrap();
    let backend_mgr = hire(
        "Backend Manager",
        RoleKind::Manager,
        Some(backend.id),
        Some(dev_dir.id),
        &[("API Design", 4)],
        &[tools::FS_READ, tools::GIT],
        RiskLevel::Low,
    )
    .await
    .unwrap();
    let qa_dir = hire(
        "QA Director",
        RoleKind::Director,
        Some(qa.id),
        Some(ceo.id),
        &[("Test Strategy", 5)],
        &[tools::FS_READ, tools::TESTS_RUN],
        RiskLevel::High,
    )
    .await
    .unwrap();
    let rustacean = hire(
        "Rustacean",
        RoleKind::Specialist,
        Some(dev.id),
        Some(dev_dir.id),
        &[("Rust", 5), ("SQL", 3)],
        &[tools::FS_READ, tools::GIT],
        RiskLevel::Low,
    )
    .await
    .unwrap();
    h.org
        .set_department_head(dev.id, Some(dev_dir.id))
        .await
        .unwrap();
    h.org
        .set_department_head(backend.id, Some(backend_mgr.id))
        .await
        .unwrap();
    h.org
        .set_department_head(qa.id, Some(qa_dir.id))
        .await
        .unwrap();

    let mut h = h;
    h.drain_events();
    let recruiter = h.org.recruiter();
    Fixture {
        h,
        recruiter,
        company,
        dev,
        backend,
        qa,
        ceo,
        dev_dir,
        backend_mgr,
        qa_dir,
        rustacean,
    }
}

fn no_approval() -> CompanyPolicy {
    CompanyPolicy {
        recruitment_requires_approval: false,
        ..Default::default()
    }
}

impl Fixture {
    /// A request for a Go developer (a skill nobody has) with a harmless tool set.
    fn another(
        &self,
        by: Option<&Employee>,
        department: Option<&Department>,
    ) -> RecruitmentRequest {
        RecruitmentRequest {
            allow_duplicate: true,
            ..self.request(by, department)
        }
    }

    fn request(
        &self,
        by: Option<&Employee>,
        department: Option<&Department>,
    ) -> RecruitmentRequest {
        RecruitmentRequest {
            department_id: department.map(|d| d.id),
            required_skills: vec![Skill::new("Go", 4)],
            responsibilities: vec!["Build services".into()],
            tool_permissions: vec![tools::FS_READ.into()],
            justification: "The backlog needs a Go developer".into(),
            ..RecruitmentRequest::new(self.company.id, by.map(|e| e.id), "Go Developer")
        }
    }

    async fn headcount(&self) -> usize {
        self.h
            .org
            .list_employees(self.company.id, false)
            .await
            .unwrap()
            .len()
    }
}

fn proposal_of(decision: RecruitmentDecision) -> RecruitmentProposal {
    match decision {
        RecruitmentDecision::Approved { proposal }
        | RecruitmentDecision::NeedsApproval { proposal } => proposal,
        other => panic!("expected a proposal, got {other:?}"),
    }
}

fn denial_of(decision: RecruitmentDecision) -> (DenialCode, String) {
    match decision {
        RecruitmentDecision::Denied { code, reason } => (code, reason),
        other => panic!("expected a denial, got {other:?}"),
    }
}

mod approved;
mod denied;
mod invalid;
mod needs_approval;
mod permissions;
mod use_existing;
