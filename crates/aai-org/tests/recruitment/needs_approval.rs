//! Proposals that need a person's approval.

use super::*;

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
