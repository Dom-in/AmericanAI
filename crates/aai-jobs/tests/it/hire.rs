use crate::common::company;
use aai_core::ApprovalPolicy;
use aai_core::id::EmployeeId;
use aai_jobs::HireRole;
use aai_jobs::tools::{researchkit, retools};
use aai_jobs::{MinTier, PolicyFlag, RESEARCHER, REVERSE_ENGINEER, builtin_profile, hire_proposal};

#[test]
fn researcher_proposal_carries_the_profile() {
    let c = company();
    let p = builtin_profile(RESEARCHER).unwrap();
    let h = hire_proposal(&p, &c, None).unwrap();
    assert!(h.requires_owner_approval);
    assert_eq!(h.profile_id, RESEARCHER);
    assert_eq!(h.company_id, c.id);
    assert_eq!(h.request.company_id, c.id);
    assert_eq!(h.request.title, "Researcher");
    assert_eq!(h.request.role_kind, HireRole::Specialist);
    assert_eq!(h.request.requested_by, None);
    assert_eq!(h.request.required_skills, p.spec.skills);
    assert_eq!(h.request.responsibilities, p.spec.duties);
    // The research notebook grant is not in the default company policy: it
    // is withheld (and flagged) until the owner allows it.
    let granted: Vec<String> = p
        .spec
        .tools
        .iter()
        .filter(|t| t.as_str() != researchkit::NOTEBOOK)
        .cloned()
        .collect();
    assert_eq!(h.request.tool_permissions, granted);
    assert_eq!(h.tools_withheld, vec![researchkit::NOTEBOOK.to_string()]);
    assert_eq!(h.policy_flags.len(), 1);
    let mut c2 = c.clone();
    c2.allowed_tools.push(researchkit::NOTEBOOK.into());
    let h2 = hire_proposal(&p, &c2, None).unwrap();
    assert_eq!(h2.request.tool_permissions, p.spec.tools);
    assert!(h2.tools_withheld.is_empty() && h2.policy_flags.is_empty());
    assert_eq!(h.min_tier, MinTier::Strong);
    assert_eq!(h.request.model_policy.preferred_tier, 4);
    assert!(h.request.description.contains("## Deliverable"));
    assert!(h.request.description.contains("cite"));
}

#[test]
fn reverse_engineer_tools_not_yet_allowed_are_withheld_and_flagged() {
    let c = company();
    let p = builtin_profile(REVERSE_ENGINEER).unwrap();
    let h = hire_proposal(&p, &c, None).unwrap();
    let mut withheld = h.tools_withheld.clone();
    withheld.sort();
    let mut expected: Vec<String> = retools::ALL.iter().map(|t| (*t).to_string()).collect();
    expected.sort();
    assert_eq!(withheld, expected);
    assert!(h.request.tool_permissions.iter().all(|t| c.allows_tool(t)));
    assert_eq!(
        h.policy_flags
            .iter()
            .filter(|f| matches!(f, PolicyFlag::ToolNotAllowed { .. }))
            .count(),
        retools::ALL.len()
    );
    assert!(h.policy_flags[0].reason().contains("aai-retools"));
    assert!(h.requires_authorisation);
    assert_eq!(h.approval_policy, ApprovalPolicy::AlwaysAsk);

    // Once the owner allows them, nothing is withheld.
    let mut c2 = c.clone();
    c2.allowed_tools
        .extend(retools::ALL.iter().map(|t| (*t).to_string()));
    let h2 = hire_proposal(&p, &c2, None).unwrap();
    assert!(h2.tools_withheld.is_empty());
}

#[test]
fn a_looser_approval_stance_is_flagged() {
    let mut c = company();
    c.approval_policy = ApprovalPolicy::AlwaysAsk;
    let p = builtin_profile(RESEARCHER).unwrap();
    let flags = p.policy_flags(&c);
    assert!(
        flags
            .iter()
            .any(|f| matches!(f, PolicyFlag::LooserApproval { .. }))
    );
}

#[test]
fn an_employee_request_keeps_the_reason() {
    let c = company();
    let ceo = EmployeeId::new();
    let h = hire_proposal(&builtin_profile(REVERSE_ENGINEER).unwrap(), &c, None)
        .unwrap()
        .requested_by(ceo, "Task 'parse legacy saves' needs binary analysis.")
        .named("Rhea");
    assert_eq!(h.request.requested_by, Some(ceo));
    assert!(
        h.request
            .justification
            .starts_with("Task 'parse legacy saves'")
    );
    assert!(h.request.justification.contains("Reverse Engineer"));
    assert_eq!(h.request.name.as_deref(), Some("Rhea"));
    assert!(h.requires_owner_approval);
}

#[test]
fn a_hand_built_invalid_profile_is_refused() {
    let mut p = builtin_profile(RESEARCHER).unwrap();
    p.spec.tools.push("not.a.tool".into());
    assert!(hire_proposal(&p, &company(), None).is_err());
}

/// The documented wiring: the request goes through aai-org's recruitment
/// engine, which accepts it as it stands.
#[tokio::test]
async fn the_request_is_accepted_by_the_recruitment_engine() {
    let db = aai_storage::Db::open_in_memory().await.unwrap();
    let org = aai_org::OrgService::new(db, aai_core::EventBus::new(64));
    let c = org
        .create_company(aai_org::NewCompany::named("Acme"))
        .await
        .unwrap();
    let facts = aai_jobs::CompanyFacts {
        id: c.id,
        name: c.name.clone(),
        allowed_tools: c.policy.allowed_tools.clone(),
        approval_policy: c.policy.approval_policy,
    };
    for id in [RESEARCHER, REVERSE_ENGINEER] {
        let h = hire_proposal(&builtin_profile(id).unwrap(), &facts, None).unwrap();
        // The documented conversion: same JSON as aai_org::RecruitmentRequest.
        let request: aai_org::RecruitmentRequest =
            serde_json::from_value(serde_json::to_value(&h.request).unwrap()).unwrap();
        assert_eq!(request.title, h.request.title);
        assert_eq!(request.role_kind, aai_org::RoleKind::Specialist);
        assert_eq!(request.tool_permissions, h.request.tool_permissions);
        assert_eq!(
            request.required_skills.len(),
            h.request.required_skills.len()
        );
        assert_eq!(
            request.model_policy.preferred_tier,
            h.request.model_policy.preferred_tier
        );
        let decision = org.recruiter().evaluate(request).await.unwrap();
        assert!(
            matches!(
                decision,
                aai_org::RecruitmentDecision::Approved { .. }
                    | aai_org::RecruitmentDecision::NeedsApproval { .. }
            ),
            "{id}: {decision:?}"
        );
    }
}

#[tokio::test]
async fn propose_hire_looks_up_the_company_and_checks_the_department() {
    use aai_core::id::{CompanyId, DepartmentId};
    let acme = company();
    let other = CompanyId::new();
    let (ours, theirs) = (DepartmentId::new(), DepartmentId::new());
    let org = crate::common::FakeOrg {
        companies: vec![acme.clone()],
        departments: vec![(ours, acme.id), (theirs, other)],
    };
    let p = builtin_profile(RESEARCHER).unwrap();
    let h = aai_jobs::propose_hire(&org, &p, acme.id, Some(ours))
        .await
        .unwrap();
    assert_eq!(h.department_id, Some(ours));
    assert_eq!(h.company_id, acme.id);
    assert!(matches!(
        aai_jobs::propose_hire(&org, &p, acme.id, Some(theirs)).await,
        Err(aai_jobs::JobsError::Invalid(_))
    ));
    assert!(matches!(
        aai_jobs::propose_hire(&org, &p, acme.id, Some(DepartmentId::new())).await,
        Err(aai_jobs::JobsError::NotFound(_))
    ));
    assert!(matches!(
        aai_jobs::propose_hire(&org, &p, other, None).await,
        Err(aai_jobs::JobsError::NotFound(_))
    ));
}
