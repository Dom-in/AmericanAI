//! Integration tests for the recruitment engine: every decision branch,
//! approval enforcement and the no-self-escalation rule.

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

// ----------------------------------------------------------------- approved

#[tokio::test]
async fn owner_requests_are_approved_and_report_to_the_department_head() {
    let mut f = fixture(CompanyPolicy::default()).await;
    let mut request = f.request(None, Some(&f.dev));
    request.tool_permissions = vec![tools::DEPLOY.into(), tools::GIT.into()];
    request.justification = String::new(); // the owner does not have to justify
    request.name = Some("Gopher".into());
    let decision = f.recruiter.evaluate(request).await.unwrap();
    let RecruitmentDecision::Approved { proposal } = decision else {
        panic!("{decision:?}")
    };
    assert_eq!(proposal.approval, ApprovalRequirement::None);
    assert!(proposal.approval_reasons.is_empty());
    assert_eq!(proposal.manager_id, Some(f.dev_dir.id));
    assert_eq!(f.headcount().await, 5, "evaluating never hires");
    assert!(f.h.drain_events().is_empty());

    // An owner request is executed with the owner flag; without it, it is refused,
    // so an agent cannot dodge the authority checks by leaving out its own id.
    let anonymous = f.recruiter.execute(&proposal, None).await;
    assert!(
        matches!(&anonymous, Err(OrgError::PermissionDenied(m)) if m.contains("owner request")),
        "{anonymous:?}"
    );
    let by_ceo = f
        .recruiter
        .execute(&proposal, Some(Approver::Employee(f.ceo.id)))
        .await;
    assert!(matches!(by_ceo, Err(OrgError::PermissionDenied(_))));
    assert_eq!(f.headcount().await, 5);

    let hired = f
        .recruiter
        .execute(&proposal, Some(Approver::Owner))
        .await
        .unwrap();
    assert_eq!(hired.name, "Gopher");
    assert_eq!(hired.title, "Go Developer");
    assert_eq!(hired.role_kind, RoleKind::Specialist);
    assert_eq!(hired.department_id, Some(f.dev.id));
    assert_eq!(hired.manager_id, Some(f.dev_dir.id));
    assert_eq!(hired.status, EmploymentStatus::Available);
    assert_eq!(hired.profile.skills, vec![Skill::new("Go", 4)]);
    assert_eq!(
        hired.profile.tool_permissions,
        vec![tools::DEPLOY.to_string(), tools::GIT.to_string()]
    );
    assert_eq!(f.h.org.get_employee(hired.id).await.unwrap(), hired);
    assert_eq!(
        f.h.org.get_department(f.dev.id).await.unwrap().head_id,
        Some(f.dev_dir.id),
        "existing head stays"
    );

    let events = f.h.drain_events();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].kind, EventKind::EmployeeHired);
    assert!(
        events[0]
            .summary
            .contains("Recruited Gopher as Go Developer in Development")
    );
    assert!(
        events[0]
            .summary
            .contains("requested by the owner, approved by the owner")
    );
    assert_eq!(events[0].payload["employee_id"], hired.id.to_string());
    assert!(events[0].payload["recruitment"]["requested_by"].is_null());
    assert_eq!(
        events[0].payload["recruitment"]["approval_required"],
        "none"
    );
}

#[tokio::test]
async fn employee_requests_are_approved_when_policy_does_not_require_approval() {
    let f = fixture(no_approval()).await;
    // A director into their own department.
    let decision = f
        .recruiter
        .evaluate(f.request(Some(&f.dev_dir), Some(&f.dev)))
        .await
        .unwrap();
    assert!(
        matches!(decision, RecruitmentDecision::Approved { .. }),
        "{decision:?}"
    );
    let hired = f
        .recruiter
        .execute(&proposal_of(decision), None)
        .await
        .unwrap();
    assert_eq!(hired.manager_id, Some(f.dev_dir.id));
    assert!(
        !hired.name.is_empty(),
        "a persona name is assigned when none is requested"
    );

    // A director into a sub-department of their own; the hire reports to that sub-department's head.
    let decision = f
        .recruiter
        .evaluate(f.another(Some(&f.dev_dir), Some(&f.backend)))
        .await
        .unwrap();
    let hired = f
        .recruiter
        .execute(&proposal_of(decision), None)
        .await
        .unwrap();
    assert_eq!(hired.manager_id, Some(f.backend_mgr.id));

    // A manager into their own department.
    let decision = f
        .recruiter
        .evaluate(f.another(Some(&f.backend_mgr), Some(&f.backend)))
        .await
        .unwrap();
    assert!(
        matches!(decision, RecruitmentDecision::Approved { .. }),
        "{decision:?}"
    );

    // evaluate_and_hire does both steps when no approval is needed.
    let (decision, hired) = f
        .recruiter
        .evaluate_and_hire(f.another(Some(&f.ceo), Some(&f.qa)), None)
        .await
        .unwrap();
    assert!(matches!(decision, RecruitmentDecision::Approved { .. }));
    assert_eq!(hired.unwrap().manager_id, Some(f.qa_dir.id));
    // ...and for the owner, with the owner flag.
    let (_, hired) = f
        .recruiter
        .evaluate_and_hire(f.another(None, Some(&f.qa)), Some(Approver::Owner))
        .await
        .unwrap();
    assert_eq!(hired.unwrap().department_id, Some(f.qa.id));
}

#[tokio::test]
async fn a_new_director_heads_a_headless_department_and_a_first_ceo_can_be_recruited() {
    let f = fixture(no_approval()).await;
    let design = f.h.department(f.company.id, "Design").await;
    let mut request = f.request(Some(&f.ceo), Some(&design));
    request.title = "Director of Design".into();
    request.role_kind = RoleKind::Director;
    let hired = f
        .recruiter
        .execute(
            &proposal_of(f.recruiter.evaluate(request).await.unwrap()),
            None,
        )
        .await
        .unwrap();
    assert_eq!(
        hired.manager_id,
        Some(f.ceo.id),
        "no head yet, so the requester manages the hire"
    );
    assert_eq!(
        f.h.org.get_department(design.id).await.unwrap().head_id,
        Some(hired.id)
    );

    // Nobody - not even the owner - can recruit a second CEO.
    let mut second = f.request(None, None);
    second.role_kind = RoleKind::Ceo;
    let (code, reason) = denial_of(f.recruiter.evaluate(second.clone()).await.unwrap());
    assert_eq!(code, DenialCode::CeoExists);
    assert!(reason.contains("already has a CEO"));
    let (code, _) = denial_of(
        f.recruiter
            .evaluate(RecruitmentRequest {
                requested_by: Some(f.ceo.id),
                ..second.clone()
            })
            .await
            .unwrap(),
    );
    assert_eq!(code, DenialCode::CeoExists);

    // Once the seat is empty the owner can fill it; employees still cannot.
    f.h.org.retire_employee(f.ceo.id).await.unwrap();
    let by_director = RecruitmentRequest {
        requested_by: Some(f.qa_dir.id),
        ..second.clone()
    };
    assert_eq!(
        denial_of(f.recruiter.evaluate(by_director).await.unwrap()).0,
        DenialCode::RoleTooSenior
    );
    let proposal = proposal_of(f.recruiter.evaluate(second).await.unwrap());
    let new_ceo = f
        .recruiter
        .execute(&proposal, Some(Approver::Owner))
        .await
        .unwrap();
    assert_eq!(
        (new_ceo.role_kind, new_ceo.manager_id),
        (RoleKind::Ceo, None)
    );
}

// ----------------------------------------------------------- needs approval

#[tokio::test]
async fn policy_approval_blocks_execution_until_a_valid_approver_agrees() {
    let mut f = fixture(CompanyPolicy::default()).await;
    let decision = f
        .recruiter
        .evaluate(f.request(Some(&f.dev_dir), Some(&f.dev)))
        .await
        .unwrap();
    let RecruitmentDecision::NeedsApproval { proposal } = decision else {
        panic!("{decision:?}")
    };
    assert_eq!(proposal.approval, ApprovalRequirement::Management);
    assert_eq!(
        proposal.approval_reasons,
        vec!["company policy requires approval for recruitment".to_string()]
    );

    // No approver: refused, nothing written.
    let r = f.recruiter.execute(&proposal, None).await;
    assert!(
        matches!(&r, Err(OrgError::ApprovalRequired(m)) if m.contains("policy requires approval")),
        "{r:?}"
    );
    assert_eq!(CoreError::from(r.unwrap_err()).code(), "approval_required");

    // evaluate_and_hire never hires when approval is pending.
    let (_, hired) = f
        .recruiter
        .evaluate_and_hire(f.request(Some(&f.dev_dir), Some(&f.dev)), None)
        .await
        .unwrap();
    assert!(hired.is_none());

    // The requester cannot approve their own request; neither can a subordinate,
    // a peer outside their chain of command (even with high authority),
    // or someone unknown.
    for (approver, why) in [
        (f.dev_dir.id, "their own"),
        (f.backend_mgr.id, "decision authority"),
        (f.qa_dir.id, "chain of command"),
    ] {
        let r = f
            .recruiter
            .execute(&proposal, Some(Approver::Employee(approver)))
            .await;
        assert!(
            matches!(&r, Err(OrgError::PermissionDenied(m)) if m.contains(why)),
            "{why}: {r:?}"
        );
    }
    let unknown = f
        .recruiter
        .execute(&proposal, Some(Approver::Employee(EmployeeId::new())))
        .await;
    assert!(matches!(unknown, Err(OrgError::EmployeeNotFound(_))));
    assert_eq!(f.headcount().await, 5);
    assert!(
        f.h.drain_events().is_empty(),
        "refused executions leave no trace of a hire"
    );

    // The CEO is above the requester and has high authority.
    let hired = f
        .recruiter
        .execute(&proposal, Some(Approver::Employee(f.ceo.id)))
        .await
        .unwrap();
    assert_eq!(hired.manager_id, Some(f.dev_dir.id));
    let events = f.h.drain_events();
    assert_eq!(events.len(), 1);
    assert!(
        events[0]
            .summary
            .contains("requested by Dev Director, approved by Ceo")
    );
    let audit = &events[0].payload["recruitment"];
    assert_eq!(audit["requested_by"], f.dev_dir.id.to_string());
    assert_eq!(audit["approved_by"]["employee"], f.ceo.id.to_string());
    assert_eq!(audit["approval_required"], "management");
    assert_eq!(audit["justification"], "The backlog needs a Go developer");

    // The owner can always approve. (The first hire is now an idle Go developer,
    // so a fresh evaluation would say "use existing"; the old proposal is still executable.)
    let again = f
        .recruiter
        .evaluate(f.request(Some(&f.dev_dir), Some(&f.dev)))
        .await
        .unwrap();
    assert!(
        matches!(again, RecruitmentDecision::UseExisting { .. }),
        "{again:?}"
    );
    f.recruiter
        .execute(&proposal, Some(Approver::Owner))
        .await
        .unwrap();
    assert_eq!(
        f.h.drain_events()[0].payload["recruitment"]["approved_by"],
        "owner"
    );

    // A suspended manager cannot approve.
    f.h.org
        .change_status(f.ceo.id, EmploymentStatus::Suspended)
        .await
        .unwrap();
    let r = f
        .recruiter
        .execute(&proposal, Some(Approver::Employee(f.ceo.id)))
        .await;
    assert!(
        matches!(&r, Err(OrgError::PermissionDenied(m)) if m.contains("not active")),
        "{r:?}"
    );
}

#[tokio::test]
async fn always_ask_companies_need_the_owner() {
    let policy = CompanyPolicy {
        recruitment_requires_approval: false,
        approval_policy: ApprovalPolicy::AlwaysAsk,
        ..Default::default()
    };
    let f = fixture(policy).await;
    let proposal = proposal_of(
        f.recruiter
            .evaluate(f.request(Some(&f.dev_dir), Some(&f.dev)))
            .await
            .unwrap(),
    );
    assert_eq!(proposal.approval, ApprovalRequirement::Owner);
    let by_ceo = f
        .recruiter
        .execute(&proposal, Some(Approver::Employee(f.ceo.id)))
        .await;
    assert!(matches!(by_ceo, Err(OrgError::PermissionDenied(_))));
    assert!(matches!(
        f.recruiter.execute(&proposal, None).await,
        Err(OrgError::ApprovalRequired(_))
    ));
    f.recruiter
        .execute(&proposal, Some(Approver::Owner))
        .await
        .unwrap();
}

// ------------------------------------------------- permission subset / escalation

#[tokio::test]
async fn agents_cannot_grant_permissions_beyond_their_own() {
    let f = fixture(no_approval()).await;

    // Within the requester's own tools: fine, no approval at all.
    let mut subset = f.request(Some(&f.dev_dir), Some(&f.dev));
    subset.tool_permissions = vec![tools::GIT.into(), tools::FS_WRITE.into()];
    let decision = f.recruiter.evaluate(subset).await.unwrap();
    assert!(
        matches!(decision, RecruitmentDecision::Approved { .. }),
        "{decision:?}"
    );

    // `deploy` is allowed by the company but the Dev Director does not hold it:
    // that is an escalation and only the human owner can approve it.
    let mut escalating = f.request(Some(&f.dev_dir), Some(&f.dev));
    escalating.tool_permissions = vec![
        tools::GIT.into(),
        tools::DEPLOY.into(),
        tools::SHELL_RUN.into(),
    ];
    let decision = f.recruiter.evaluate(escalating).await.unwrap();
    let RecruitmentDecision::NeedsApproval { proposal } = decision else {
        panic!("{decision:?}")
    };
    assert_eq!(proposal.approval, ApprovalRequirement::Owner);
    assert_eq!(proposal.approval_reasons.len(), 1);
    let reason = &proposal.approval_reasons[0];
    assert!(
        reason.contains(tools::DEPLOY)
            && reason.contains(tools::SHELL_RUN)
            && !reason.contains("git"),
        "{reason}"
    );

    assert!(matches!(
        f.recruiter.execute(&proposal, None).await,
        Err(OrgError::ApprovalRequired(_))
    ));
    // Not even the CEO - who holds those tools personally - can wave it through for the director.
    let by_ceo = f
        .recruiter
        .execute(&proposal, Some(Approver::Employee(f.ceo.id)))
        .await;
    assert!(
        matches!(&by_ceo, Err(OrgError::PermissionDenied(m)) if m.contains("only the owner")),
        "{by_ceo:?}"
    );
    assert_eq!(f.headcount().await, 5);
    let hired = f
        .recruiter
        .execute(&proposal, Some(Approver::Owner))
        .await
        .unwrap();
    assert!(hired.profile.has_tool(tools::DEPLOY));

    // The CEO holds every tool, so the same request from the CEO is no escalation.
    let mut by_ceo = f.request(Some(&f.ceo), Some(&f.dev));
    by_ceo.tool_permissions = vec![tools::DEPLOY.into()];
    by_ceo.allow_duplicate = true;
    assert!(matches!(
        f.recruiter.evaluate(by_ceo).await.unwrap(),
        RecruitmentDecision::Approved { .. }
    ));

    // More decision authority than the requester has is an escalation too.
    let mut powerful = f.request(Some(&f.dev_dir), Some(&f.dev));
    powerful.allow_duplicate = true;
    powerful.decision_authority = RiskLevel::High;
    let proposal = proposal_of(f.recruiter.evaluate(powerful).await.unwrap());
    assert_eq!(proposal.approval, ApprovalRequirement::Owner);
    assert!(proposal.approval_reasons[0].contains("decision authority"));
}

#[tokio::test]
async fn tampering_with_an_approved_proposal_does_not_bypass_the_rules() {
    let f = fixture(no_approval()).await;
    let decision = f
        .recruiter
        .evaluate(f.request(Some(&f.dev_dir), Some(&f.dev)))
        .await
        .unwrap();
    let RecruitmentDecision::Approved { proposal } = decision else {
        panic!("{decision:?}")
    };

    // Sneak in a tool the requester does not have and claim no approval is needed.
    let mut tampered = proposal.clone();
    tampered.profile.tool_permissions.push(tools::DEPLOY.into());
    tampered.approval = ApprovalRequirement::None;
    tampered.approval_reasons.clear();
    let r = f.recruiter.execute(&tampered, None).await;
    assert!(
        matches!(&r, Err(OrgError::ApprovalRequired(m)) if m.contains(tools::DEPLOY)),
        "{r:?}"
    );

    // Raise the recruit's authority.
    let mut tampered = proposal.clone();
    tampered.profile.decision_authority = RiskLevel::Critical;
    assert!(matches!(
        f.recruiter.execute(&tampered, None).await,
        Err(OrgError::ApprovalRequired(_))
    ));

    // Drop the requester to pose as the owner: refused without the owner flag.
    let mut tampered = proposal.clone();
    tampered.requested_by = None;
    tampered.profile.tool_permissions.push(tools::DEPLOY.into());
    let r = f.recruiter.execute(&tampered, None).await;
    assert!(
        matches!(&r, Err(OrgError::PermissionDenied(m)) if m.contains("owner request")),
        "{r:?}"
    );

    // Upgrade the role to one the requester may not recruit.
    let mut tampered = proposal.clone();
    tampered.role_kind = RoleKind::Director;
    let r = f.recruiter.execute(&tampered, None).await;
    assert!(
        matches!(&r, Err(OrgError::PermissionDenied(m)) if m.contains("cannot recruit a director")),
        "{r:?}"
    );

    // Move the hire into a department outside the requester's reach.
    let mut tampered = proposal.clone();
    tampered.department_id = Some(f.qa.id);
    assert!(matches!(
        f.recruiter.execute(&tampered, None).await,
        Err(OrgError::PermissionDenied(_))
    ));

    // A tool outside the company's policy is refused even with the owner's approval.
    let mut tampered = proposal.clone();
    tampered
        .profile
        .tool_permissions
        .push("launch.missiles".into());
    let r = f.recruiter.execute(&tampered, Some(Approver::Owner)).await;
    assert!(
        matches!(&r, Err(OrgError::PermissionDenied(m)) if m.contains("launch.missiles")),
        "{r:?}"
    );

    assert_eq!(
        f.headcount().await,
        5,
        "none of the tampered proposals hired anyone"
    );
    f.recruiter
        .execute(&proposal, None)
        .await
        .expect("the untouched proposal is still fine");
}

#[tokio::test]
async fn proposals_are_rechecked_against_the_current_state() {
    let f = fixture(CompanyPolicy {
        max_employees: 6,
        ..no_approval()
    })
    .await;
    let first = proposal_of(
        f.recruiter
            .evaluate(f.request(Some(&f.dev_dir), Some(&f.dev)))
            .await
            .unwrap(),
    );
    f.recruiter.execute(&first, None).await.unwrap();
    // The company is now full: replaying the (stale) proposal fails.
    let r = f.recruiter.execute(&first, None).await;
    assert!(
        matches!(&r, Err(OrgError::PolicyLimit(m)) if m.contains("maximum of 6")),
        "{r:?}"
    );

    // Policy tightened between evaluation and execution.
    let f = fixture(no_approval()).await;
    let proposal = proposal_of(
        f.recruiter
            .evaluate(f.request(Some(&f.dev_dir), Some(&f.dev)))
            .await
            .unwrap(),
    );
    f.h.org
        .update_company(
            f.company.id,
            CompanyPatch {
                policy: Some(CompanyPolicy::default()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert!(matches!(
        f.recruiter.execute(&proposal, None).await,
        Err(OrgError::ApprovalRequired(_))
    ));

    // The requester was suspended in the meantime.
    f.h.org
        .change_status(f.dev_dir.id, EmploymentStatus::Suspended)
        .await
        .unwrap();
    let r = f.recruiter.execute(&proposal, Some(Approver::Owner)).await;
    assert!(
        matches!(&r, Err(OrgError::PermissionDenied(m)) if m.contains("suspended")),
        "{r:?}"
    );
}

// ------------------------------------------------------------- use existing

#[tokio::test]
async fn an_idle_employee_who_covers_the_skills_is_used_instead_of_hiring() {
    let f = fixture(CompanyPolicy::default()).await;
    let rust_request = |by: &Employee, skills: &[(&str, u8)]| RecruitmentRequest {
        required_skills: skills.iter().map(|(n, l)| Skill::new(*n, *l)).collect(),
        title: "Rust Developer".into(),
        ..f.request(Some(by), Some(&f.dev))
    };

    // Names are normalised and a higher level than required is a full match.
    let decision = f
        .recruiter
        .evaluate(rust_request(&f.dev_dir, &[("  rust ", 4), ("SQL", 3)]))
        .await
        .unwrap();
    let RecruitmentDecision::UseExisting {
        employee,
        match_score,
        skill_match,
    } = decision
    else {
        panic!("{decision:?}")
    };
    assert_eq!(employee.id, f.rustacean.id);
    assert_eq!(employee.department_name.as_deref(), Some("Development"));
    assert!((match_score - 1.0).abs() < 1e-9);
    assert!(skill_match.missing.is_empty());

    // Slightly below the required level still counts when the weighted score reaches 0.8:
    // Rust 5/5 + SQL 3/5 = 8/10.
    let decision = f
        .recruiter
        .evaluate(rust_request(&f.dev_dir, &[("Rust", 5), ("SQL", 5)]))
        .await
        .unwrap();
    let RecruitmentDecision::UseExisting {
        match_score,
        skill_match,
        ..
    } = decision
    else {
        panic!("{decision:?}")
    };
    assert!((match_score - 0.8).abs() < 1e-9);
    assert_eq!(skill_match.below_level, vec!["SQL".to_string()]);

    // A missing skill means no match, however good the rest is.
    let decision = f
        .recruiter
        .evaluate(rust_request(&f.dev_dir, &[("Rust", 5), ("Kubernetes", 1)]))
        .await
        .unwrap();
    assert!(
        matches!(decision, RecruitmentDecision::NeedsApproval { .. }),
        "{decision:?}"
    );

    // The requester can insist on a new hire (more capacity) - approval rules still apply.
    let mut insist = rust_request(&f.dev_dir, &[("Rust", 4)]);
    insist.allow_duplicate = true;
    assert!(matches!(
        f.recruiter.evaluate(insist).await.unwrap(),
        RecruitmentDecision::NeedsApproval { .. }
    ));

    // A different kind of role is not covered by a specialist.
    let mut manager_role = rust_request(&f.ceo, &[("Rust", 4)]);
    manager_role.role_kind = RoleKind::Manager;
    assert!(matches!(
        f.recruiter.evaluate(manager_role).await.unwrap(),
        RecruitmentDecision::NeedsApproval { .. }
    ));

    // No capacity: busy, suspended or retired employees are not offered.
    for status in [EmploymentStatus::Working, EmploymentStatus::Suspended] {
        f.h.org.change_status(f.rustacean.id, status).await.unwrap();
        let decision = f
            .recruiter
            .evaluate(rust_request(&f.dev_dir, &[("Rust", 4)]))
            .await
            .unwrap();
        assert!(
            matches!(decision, RecruitmentDecision::NeedsApproval { .. }),
            "{status}: {decision:?}"
        );
        if status == EmploymentStatus::Working {
            f.h.org
                .change_status(f.rustacean.id, EmploymentStatus::Available)
                .await
                .unwrap();
        }
    }
    f.h.org.retire_employee(f.rustacean.id).await.unwrap();
    let decision = f
        .recruiter
        .evaluate(rust_request(&f.dev_dir, &[("Rust", 4)]))
        .await
        .unwrap();
    assert!(
        matches!(decision, RecruitmentDecision::NeedsApproval { .. }),
        "{decision:?}"
    );
}

#[tokio::test]
async fn the_best_existing_match_wins_and_reuse_beats_capacity_limits() {
    let f = fixture(CompanyPolicy {
        max_employees: 7,
        ..Default::default()
    })
    .await;
    let c = f.company.id;
    let mut weaker = new_employee(
        c,
        "Junior",
        RoleKind::Specialist,
        Some(f.dev.id),
        Some(f.dev_dir.id),
    );
    weaker.profile = profile(&[("Rust", 4)], &[tools::FS_READ]);
    let weaker = f.h.org.hire_employee(weaker).await.unwrap();
    let mut qa_rust = new_employee(
        c,
        "Tester",
        RoleKind::Specialist,
        Some(f.qa.id),
        Some(f.qa_dir.id),
    );
    qa_rust.profile = profile(&[("Rust", 5)], &[tools::FS_READ]);
    let qa_rust = f.h.org.hire_employee(qa_rust).await.unwrap();
    assert_eq!(f.headcount().await, 7, "the company is now full");

    let request = |dept: &Department, level| RecruitmentRequest {
        required_skills: vec![Skill::new("Rust", level)],
        ..f.request(Some(&f.ceo), Some(dept))
    };
    let chosen = |d: RecruitmentDecision| match d {
        RecruitmentDecision::UseExisting { employee, .. } => employee.id,
        other => panic!("{other:?}"),
    };
    // Level 5 required: Rustacean and Tester score 1.0, Junior 0.8. Ties go to the requested department.
    assert_eq!(
        chosen(f.recruiter.evaluate(request(&f.dev, 5)).await.unwrap()),
        f.rustacean.id
    );
    assert_eq!(
        chosen(f.recruiter.evaluate(request(&f.qa, 5)).await.unwrap()),
        qa_rust.id
    );
    // With the two experts busy, the junior (0.8) is still good enough.
    f.h.org
        .change_status(f.rustacean.id, EmploymentStatus::Working)
        .await
        .unwrap();
    f.h.org
        .change_status(qa_rust.id, EmploymentStatus::Reviewing)
        .await
        .unwrap();
    assert_eq!(
        chosen(f.recruiter.evaluate(request(&f.qa, 5)).await.unwrap()),
        weaker.id
    );

    // With nobody suitable left, the full company is the answer.
    f.h.org
        .change_status(weaker.id, EmploymentStatus::OnBreak)
        .await
        .unwrap();
    let (code, _) = denial_of(f.recruiter.evaluate(request(&f.qa, 5)).await.unwrap());
    assert_eq!(code, DenialCode::CompanyAtCapacity);
}

// ------------------------------------------------------------------- denied

#[tokio::test]
async fn requests_beyond_the_requesters_authority_are_denied() {
    let f = fixture(no_approval()).await;

    // Specialists cannot recruit at all.
    let (code, reason) = denial_of(
        f.recruiter
            .evaluate(f.request(Some(&f.rustacean), Some(&f.dev)))
            .await
            .unwrap(),
    );
    assert_eq!(code, DenialCode::RequesterNotAuthorized);
    assert!(reason.contains("only the CEO, directors and managers"));

    // A manager only recruits into their own department or below it - not the parent, not a sibling tree.
    for target in [Some(&f.dev), Some(&f.qa), None] {
        let (code, reason) = denial_of(
            f.recruiter
                .evaluate(f.request(Some(&f.backend_mgr), target))
                .await
                .unwrap(),
        );
        assert_eq!(code, DenialCode::OutsideRequesterDepartment, "{reason}");
    }
    let (code, reason) = denial_of(
        f.recruiter
            .evaluate(f.request(Some(&f.dev_dir), Some(&f.qa)))
            .await
            .unwrap(),
    );
    assert_eq!(code, DenialCode::OutsideRequesterDepartment);
    assert!(
        reason.contains("Development") && reason.contains("Quality Assurance"),
        "{reason}"
    );
    // The CEO may recruit anywhere, including outside any department.
    let anywhere = f
        .recruiter
        .evaluate(f.request(Some(&f.ceo), None))
        .await
        .unwrap();
    assert!(
        matches!(anywhere, RecruitmentDecision::Approved { .. }),
        "{anywhere:?}"
    );

    // Only roles below one's own.
    let role = |by: &Employee, dept: &Department, kind| RecruitmentRequest {
        role_kind: kind,
        ..f.request(Some(by), Some(dept))
    };
    for (by, dept, kind) in [
        (&f.backend_mgr, &f.backend, RoleKind::Manager),
        (&f.backend_mgr, &f.backend, RoleKind::Director),
        (&f.dev_dir, &f.dev, RoleKind::Director),
    ] {
        let (code, _) = denial_of(f.recruiter.evaluate(role(by, dept, kind)).await.unwrap());
        assert_eq!(
            code,
            DenialCode::RoleTooSenior,
            "{} recruiting a {kind}",
            by.name
        );
    }
    let ok = f
        .recruiter
        .evaluate(role(&f.dev_dir, &f.backend, RoleKind::Manager))
        .await
        .unwrap();
    assert!(matches!(ok, RecruitmentDecision::Approved { .. }), "{ok:?}");

    // Suspended requesters are refused.
    f.h.org
        .change_status(f.dev_dir.id, EmploymentStatus::Suspended)
        .await
        .unwrap();
    let (code, _) = denial_of(
        f.recruiter
            .evaluate(f.request(Some(&f.dev_dir), Some(&f.dev)))
            .await
            .unwrap(),
    );
    assert_eq!(code, DenialCode::RequesterInactive);
}

#[tokio::test]
async fn policy_limits_and_the_tool_ceiling_deny_requests() {
    // Company limit: 5 employees already, limit 5.
    let f = fixture(CompanyPolicy {
        max_employees: 5,
        ..no_approval()
    })
    .await;
    for by in [Some(&f.ceo), None] {
        let (code, reason) = denial_of(
            f.recruiter
                .evaluate(f.request(by, Some(&f.qa)))
                .await
                .unwrap(),
        );
        assert_eq!(code, DenialCode::CompanyAtCapacity);
        assert!(reason.contains("maximum of 5"), "{reason}");
    }

    // Department limit: Development has 2 (director + Rustacean), limit 2.
    let f = fixture(CompanyPolicy {
        max_employees_per_department: 2,
        ..no_approval()
    })
    .await;
    let (code, reason) = denial_of(
        f.recruiter
            .evaluate(f.request(Some(&f.dev_dir), Some(&f.dev)))
            .await
            .unwrap(),
    );
    assert_eq!(code, DenialCode::DepartmentAtCapacity);
    assert!(reason.contains("Development"), "{reason}");
    let elsewhere = f
        .recruiter
        .evaluate(f.request(Some(&f.dev_dir), Some(&f.backend)))
        .await
        .unwrap();
    assert!(
        matches!(elsewhere, RecruitmentDecision::Approved { .. }),
        "other departments still have room"
    );

    // Tools outside company policy are denied for everyone, the owner included.
    let allowed = vec![tools::FS_READ.to_string(), tools::GIT.to_string()];
    let f = fixture_with_tools(allowed).await;
    for by in [Some(&f.ceo), None] {
        let mut request = f.request(by, Some(&f.dev));
        request.tool_permissions = vec![tools::GIT.into(), tools::DEPLOY.into()];
        let (code, reason) = denial_of(f.recruiter.evaluate(request).await.unwrap());
        assert_eq!(code, DenialCode::ToolNotAllowed);
        assert!(
            reason.contains(tools::DEPLOY) && !reason.contains("git,"),
            "{reason}"
        );
    }
}

/// A small company whose policy only allows the given tools.
async fn fixture_with_tools(allowed: Vec<String>) -> Fixture {
    // Build with the default policy (the fixture's employees hold more tools), then narrow it.
    let f = fixture(no_approval()).await;
    let policy = CompanyPolicy {
        allowed_tools: allowed,
        ..no_approval()
    };
    f.h.org
        .update_company(
            f.company.id,
            CompanyPatch {
                policy: Some(policy),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    f
}

// ----------------------------------------------------------------- invalid

#[tokio::test]
async fn malformed_requests_are_errors_not_decisions() {
    let f = fixture(CompanyPolicy::default()).await;
    let other = f.h.company("Other", CompanyPolicy::default()).await;
    let foreign_dept = f.h.department(other.id, "Dev").await;
    let foreigner =
        f.h.hire(other.id, "Foreign Ceo", RoleKind::Ceo, None, None)
            .await;

    let mut blank_title = f.request(Some(&f.ceo), Some(&f.dev));
    blank_title.title = " ".into();
    assert!(matches!(
        f.recruiter.evaluate(blank_title).await,
        Err(OrgError::Invalid(_))
    ));

    let mut no_reason = f.request(Some(&f.ceo), Some(&f.dev));
    no_reason.justification = "  ".into();
    let r = f.recruiter.evaluate(no_reason).await;
    assert!(
        matches!(&r, Err(OrgError::Invalid(m)) if m.contains("justification")),
        "{r:?}"
    );

    let mut bad_skill = f.request(Some(&f.ceo), Some(&f.dev));
    bad_skill.required_skills = vec![Skill::new("Go", 0)];
    assert!(matches!(
        f.recruiter.evaluate(bad_skill).await,
        Err(OrgError::Invalid(_))
    ));

    // Employees and departments of another company are not valid references.
    let r = f
        .recruiter
        .evaluate(f.request(Some(&foreigner), Some(&f.dev)))
        .await;
    assert!(
        matches!(&r, Err(OrgError::Invalid(m)) if m.contains("not an employee of company")),
        "{r:?}"
    );
    assert!(matches!(
        f.recruiter
            .evaluate(f.request(Some(&f.ceo), Some(&foreign_dept)))
            .await,
        Err(OrgError::Invalid(_))
    ));

    let mut no_company = f.request(None, None);
    no_company.company_id = aai_core::id::CompanyId::new();
    assert!(matches!(
        f.recruiter.evaluate(no_company).await,
        Err(OrgError::CompanyNotFound(_))
    ));
}

#[tokio::test]
async fn decisions_serialise_with_a_tag_for_the_ui() {
    let f = fixture(CompanyPolicy::default()).await;
    let needs = f
        .recruiter
        .evaluate(f.request(Some(&f.dev_dir), Some(&f.dev)))
        .await
        .unwrap();
    let json = serde_json::to_value(&needs).unwrap();
    assert_eq!(json["decision"], "needs_approval");
    assert_eq!(json["proposal"]["approval"], "management");
    assert_eq!(
        serde_json::from_value::<RecruitmentDecision>(json).unwrap(),
        needs
    );

    let denied = f
        .recruiter
        .evaluate(f.request(Some(&f.rustacean), Some(&f.dev)))
        .await
        .unwrap();
    let json = serde_json::to_value(&denied).unwrap();
    assert_eq!(
        (json["decision"].as_str(), json["code"].as_str()),
        (Some("denied"), Some("requester_not_authorized"))
    );

    // Requests deserialise from the minimal JSON a model would produce.
    let minimal = serde_json::json!({ "company_id": f.company.id, "title": "Go Developer" });
    let request: RecruitmentRequest = serde_json::from_value(minimal).unwrap();
    assert_eq!(request.role_kind, RoleKind::Specialist);
    assert_eq!(request.decision_authority, RiskLevel::Low);
    assert!(!request.allow_duplicate && request.requested_by.is_none());
}
