//! Malformed proposals.

use super::*;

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
