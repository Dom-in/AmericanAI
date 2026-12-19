//! Permission subsets and escalation.

use super::*;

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
