//! Proposals the policy approves outright.

use super::*;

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
