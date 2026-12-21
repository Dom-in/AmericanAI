//! Employee detail and profile updates.

use super::*;

#[tokio::test]
async fn employee_details_and_profile_updates() {
    let mut h = Harness::new().await;
    let c = h.company("Acme", CompanyPolicy::default()).await;
    let other = h.company("Other", CompanyPolicy::default()).await;
    let foreign_dept = h.department(other.id, "Dev").await;
    let mut input = new_employee(c.id, "Ada", RoleKind::Specialist, None, None);
    input.profile = profile(&[("Rust", 3)], &[tools::GIT, tools::DEPLOY, tools::FS_READ]);
    let e = h.org.hire_employee(input).await.unwrap();
    h.drain_events();

    let patch = EmployeePatch {
        title: Some(" Senior Developer ".into()),
        description: Some("Leads".into()),
        ..Default::default()
    };
    let updated = h.org.update_employee(e.id, patch).await.unwrap();
    assert_eq!(
        (updated.name.as_str(), updated.title.as_str()),
        ("Ada", "Senior Developer")
    );
    assert!(updated.updated_at >= e.updated_at);
    assert_eq!(h.drain_kinds(), vec![EventKind::EmployeeUpdated]);
    let blank = EmployeePatch {
        name: Some("".into()),
        ..Default::default()
    };
    assert!(matches!(
        h.org.update_employee(e.id, blank).await,
        Err(OrgError::Invalid(_))
    ));
    h.org
        .update_employee(e.id, EmployeePatch::default())
        .await
        .unwrap();
    assert!(h.drain_events().is_empty(), "an empty patch is a no-op");

    let mut next = updated.profile.clone();
    next.skills.push(aai_org::Skill::new("SQL", 4));
    next.decision_authority = RiskLevel::Medium;
    let with_profile = h.org.update_profile(e.id, next.clone()).await.unwrap();
    assert_eq!(with_profile.profile.skills.len(), 2);
    assert_eq!(
        h.org.get_employee(e.id).await.unwrap().profile,
        with_profile.profile
    );
    assert_eq!(
        with_profile.profile.avatar, e.profile.avatar,
        "the avatar is kept"
    );
    assert_eq!(h.drain_kinds(), vec![EventKind::EmployeeUpdated]);

    let mut illegal = next.clone();
    illegal.tool_permissions.push("launch.missiles".into());
    let r = h.org.update_profile(e.id, illegal).await;
    assert!(
        matches!(&r, Err(OrgError::PermissionDenied(m)) if m.contains("launch.missiles")),
        "{r:?}"
    );
    let mut wrong_dept = next.clone();
    wrong_dept.dotted_line_departments = vec![foreign_dept.id];
    assert!(matches!(
        h.org.update_profile(e.id, wrong_dept).await,
        Err(OrgError::Invalid(_))
    ));
    let mut bad_tier = next;
    bad_tier.model_policy.preferred_tier = 0;
    assert!(matches!(
        h.org.update_profile(e.id, bad_tier).await,
        Err(OrgError::Invalid(_))
    ));
    assert_eq!(
        h.org.get_employee(e.id).await.unwrap().profile,
        with_profile.profile
    );

    // Narrowing company policy takes tools away immediately, without rewriting profiles.
    let all = h.org.effective_tools(e.id).await.unwrap();
    assert_eq!(
        all,
        vec![
            tools::DEPLOY.to_string(),
            tools::FS_READ.to_string(),
            tools::GIT.to_string()
        ]
    );
    let narrow = CompanyPolicy {
        allowed_tools: vec![tools::GIT.into(), tools::FS_READ.into()],
        ..Default::default()
    };
    h.org
        .update_company(
            c.id,
            CompanyPatch {
                policy: Some(narrow),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(
        h.org.effective_tools(e.id).await.unwrap(),
        vec![tools::FS_READ.to_string(), tools::GIT.to_string()]
    );
    h.org
        .change_status(e.id, EmploymentStatus::Suspended)
        .await
        .unwrap();
    assert!(
        h.org.effective_tools(e.id).await.unwrap().is_empty(),
        "suspended employees may use nothing"
    );
}

#[tokio::test]
async fn an_employees_own_approval_policy_only_makes_the_companys_stricter() {
    use aai_core::ApprovalPolicy::{
        AllowWithinLimits as Allow, AlwaysAsk as Always, AskForHighRisk as Ask,
    };
    let h = Harness::new().await;
    let c = h.company("Acme", CompanyPolicy::default()).await;
    let e = h.hire(c.id, "Ada", RoleKind::Specialist, None, None).await;
    for (company, own, wanted) in [
        (Ask, None, Ask),
        (Ask, Some(Always), Always),
        (Always, Some(Allow), Always),
        (Allow, Some(Ask), Ask),
    ] {
        let policy = CompanyPolicy {
            approval_policy: company,
            ..Default::default()
        };
        let patch = CompanyPatch {
            policy: Some(policy),
            ..Default::default()
        };
        h.org.update_company(c.id, patch).await.unwrap();
        let mut profile = h.org.get_employee(e.id).await.unwrap().profile;
        profile.approval_policy = own;
        h.org.update_profile(e.id, profile).await.unwrap();
        assert_eq!(h.org.approval_policy_of(e.id).await.unwrap(), wanted);
    }
}
