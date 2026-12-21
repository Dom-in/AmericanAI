//! Applying a setup fix from the checkup: only after a person's click, only
//! through the authorised call it names (so it is on the audit trail), and
//! only ever stricter.

use aai_app::AppCore;
use aai_app::checkup::FixOutcome;
use aai_checkup::{CheckupConfig, FixAction};
use aai_core::{ApprovalPolicy, CoreError, RiskLevel};
use aai_org::{CompanyPatch, NewCompany, NewEmployee, RoleKind};
use aai_security::{Actor, AuditQuery};

async fn world() -> (AppCore, Actor, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let core = AppCore::open_in_memory_at(dir.path()).await.unwrap();
    let authority = core.security.take_session_authority().unwrap();
    authority.bootstrap_owner("Owner", None).await.unwrap();
    let (session, _) = authority.start_unlocked_session().await.unwrap();
    (core, session.actor(), dir)
}

async fn audited(core: &AppCore, owner: &Actor, action: &str) -> usize {
    core.security
        .query_audit(
            owner,
            &AuditQuery {
                action: Some(action.into()),
                ..Default::default()
            },
        )
        .await
        .unwrap()
        .entries
        .len()
}

#[tokio::test]
async fn a_loose_company_policy_is_tightened_through_the_audited_update() {
    let (core, owner, _dir) = world().await;
    let company = core
        .org
        .create_company(NewCompany::named("Studio"))
        .await
        .unwrap();
    let mut policy = company.policy.clone();
    policy.approval_policy = ApprovalPolicy::AllowWithinLimits;
    policy.recruitment_requires_approval = false;
    core.admin_update_company(
        &owner,
        company.id,
        CompanyPatch {
            policy: Some(policy),
            ..Default::default()
        },
    )
    .await
    .unwrap();

    // The checkup offers the fix; applying it changes the company.
    let report = core.checkup(&CheckupConfig::default()).await;
    let fix = report
        .findings
        .iter()
        .filter_map(|f| f.fix.as_ref())
        .find(|f| matches!(f.action, FixAction::SetCompanyApprovalPolicy { .. }))
        .expect("a fix for the loose approval policy")
        .action
        .clone();
    let before = audited(&core, &owner, "policy.change").await;
    let out = core.checkup_apply_fix(&owner, &fix).await.unwrap();
    assert!(matches!(out, FixOutcome::Applied { .. }));
    let now = core.org.get_company(company.id).await.unwrap();
    assert_eq!(now.policy.approval_policy, ApprovalPolicy::AskForHighRisk);
    assert_eq!(audited(&core, &owner, "policy.change").await, before + 1);

    let hires = FixAction::RequireRecruitmentApproval {
        company_id: company.id.to_string(),
    };
    core.checkup_apply_fix(&owner, &hires).await.unwrap();
    let now = core.org.get_company(company.id).await.unwrap();
    assert!(now.policy.recruitment_requires_approval);

    // A "fix" that would loosen the policy is refused.
    let loosen = FixAction::SetCompanyApprovalPolicy {
        company_id: company.id.to_string(),
        policy: ApprovalPolicy::AllowWithinLimits,
    };
    let r = core.checkup_apply_fix(&owner, &loosen).await;
    assert!(matches!(r, Err(CoreError::Invalid(_))), "{r:?}");
}

#[tokio::test]
async fn decision_authority_is_only_lowered_and_only_by_a_person() {
    let (core, owner, _dir) = world().await;
    let company = core
        .org
        .create_company(NewCompany::named("Studio"))
        .await
        .unwrap()
        .id;
    let mut hire = NewEmployee::new(company, "Rhea", "Lead", RoleKind::Manager);
    hire.profile.decision_authority = RiskLevel::Critical;
    let rhea = core.org.hire_employee(hire).await.unwrap().id;

    let lower = FixAction::SetEmployeeDecisionAuthority {
        employee_id: rhea.to_string(),
        level: RiskLevel::High,
    };
    for actor in [Actor::System, Actor::Employee(rhea)] {
        let r = core.checkup_apply_fix(&actor, &lower).await;
        assert!(matches!(r, Err(CoreError::PermissionDenied(_))), "{r:?}");
    }
    core.checkup_apply_fix(&owner, &lower).await.unwrap();
    let e = core.org.get_employee(rhea).await.unwrap();
    assert_eq!(e.profile.decision_authority, RiskLevel::High);

    let raise = FixAction::SetEmployeeDecisionAuthority {
        employee_id: rhea.to_string(),
        level: RiskLevel::Critical,
    };
    assert!(core.checkup_apply_fix(&owner, &raise).await.is_err());
}

#[tokio::test]
async fn screens_navigate_and_a_fix_for_something_unknown_says_so() {
    let (core, owner, _dir) = world().await;
    let open = FixAction::OpenScreen {
        route: "/settings".into(),
    };
    match core.checkup_apply_fix(&owner, &open).await.unwrap() {
        FixOutcome::Navigate { route } => assert_eq!(route, "/settings"),
        other => panic!("{other:?}"),
    }
    let unpair = |device_id: String| FixAction::RevokeBridgePeer { device_id };
    let r = core.checkup_apply_fix(&owner, &unpair("d".into())).await;
    assert!(matches!(r, Err(CoreError::Invalid(_))), "{r:?}");
    let unknown = aai_core::id::DeviceId::new().to_string();
    let r = core.checkup_apply_fix(&owner, &unpair(unknown)).await;
    assert!(matches!(r, Err(CoreError::NotFound { .. })), "{r:?}");
    let bad = FixAction::RequireRecruitmentApproval {
        company_id: "not-an-id".into(),
    };
    assert!(core.checkup_apply_fix(&owner, &bad).await.is_err());
}
