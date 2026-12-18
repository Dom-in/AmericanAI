//! Proposals the policy denies.

use super::*;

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
