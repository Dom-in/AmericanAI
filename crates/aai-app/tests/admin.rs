//! Company, employee and provider-account changes are a person's decision:
//! authorised with the acting user and on the audit trail, the policy with
//! its value before and after.

use aai_app::AppCore;
use aai_core::{ApprovalPolicy, CoreError};
use aai_gateway::{AccountPatch, NewAccount, ProviderKind};
use aai_org::{CompanyPatch, EmployeePatch, EmploymentStatus, NewCompany, NewEmployee, RoleKind};
use aai_security::{Actor, AuditOutcome, AuditQuery, AuditRecord};

async fn world() -> (AppCore, Actor, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let core = AppCore::open_in_memory_at(dir.path()).await.unwrap();
    let authority = core.security.take_session_authority().unwrap();
    authority.bootstrap_owner("Owner", None).await.unwrap();
    let (session, _) = authority.start_unlocked_session().await.unwrap();
    (core, session.actor(), dir)
}

async fn audit(core: &AppCore, owner: &Actor, action: &str) -> Vec<AuditRecord> {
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
}

fn denied<T: std::fmt::Debug>(r: Result<T, CoreError>) -> bool {
    matches!(r, Err(CoreError::PermissionDenied(_)))
}

#[tokio::test]
async fn a_policy_change_needs_a_person_and_records_before_and_after() {
    let (core, owner, _dir) = world().await;
    let company = core
        .admin_create_company(&owner, NewCompany::named("Studio"))
        .await
        .unwrap();
    let mut wide = company.policy.clone();
    wide.approval_policy = ApprovalPolicy::AllowWithinLimits;
    wide.allowed_tools.push("shell.exec".into());
    let patch = || CompanyPatch {
        policy: Some(wide.clone()),
        ..Default::default()
    };

    // Nobody but a signed-in person: not the system, not an AI employee.
    for actor in [
        Actor::System,
        Actor::Employee(aai_core::id::EmployeeId::new()),
    ] {
        assert!(denied(
            core.admin_update_company(&actor, company.id, patch()).await
        ));
    }
    assert_eq!(
        core.org.get_company(company.id).await.unwrap().policy,
        company.policy,
        "a refused change changes nothing"
    );
    let refusals = audit(&core, &owner, "policy.change").await;
    assert!(
        refusals.iter().all(|r| r.outcome == AuditOutcome::Denied) && !refusals.is_empty(),
        "refusals are on record"
    );

    let updated = core
        .admin_update_company(&owner, company.id, patch())
        .await
        .unwrap();
    assert_eq!(
        updated.policy.approval_policy,
        ApprovalPolicy::AllowWithinLimits
    );
    let allowed: Vec<_> = audit(&core, &owner, "policy.change")
        .await
        .into_iter()
        .filter(|r| r.outcome == AuditOutcome::Allowed)
        .collect();
    assert_eq!(allowed.len(), 1);
    let d = &allowed[0].details;
    assert_eq!(d["before"]["approval_policy"], "ask_for_high_risk");
    assert_eq!(d["after"]["approval_policy"], "allow_within_limits");

    // A rename is a company update, not a policy change.
    core.admin_update_company(
        &owner,
        company.id,
        CompanyPatch {
            name: Some("Studio Two".into()),
            policy: Some(updated.policy.clone()),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(
        audit(&core, &owner, "policy.change")
            .await
            .iter()
            .filter(|r| r.outcome == AuditOutcome::Allowed)
            .count(),
        1
    );
    assert!(
        audit(&core, &owner, "company.update")
            .await
            .iter()
            .any(|r| r.outcome == AuditOutcome::Allowed)
    );
    assert!(denied(
        core.admin_update_company(
            &Actor::System,
            company.id,
            CompanyPatch {
                name: Some("Hijacked".into()),
                ..Default::default()
            }
        )
        .await
    ));
}

#[tokio::test]
async fn employee_changes_are_authorised_and_audited() {
    let (core, owner, _dir) = world().await;
    let company = core
        .admin_create_company(&owner, NewCompany::named("Studio"))
        .await
        .unwrap()
        .id;
    let new = || NewEmployee::new(company, "Ada", "Developer", RoleKind::Specialist);
    assert!(denied(
        core.admin_hire_employee(&Actor::System, new()).await
    ));
    let ada = core.admin_hire_employee(&owner, new()).await.unwrap().id;
    let mut tooled = new();
    tooled.profile.tool_permissions = vec!["files.read".into()];
    core.admin_hire_employee(&owner, tooled).await.unwrap();
    assert!(
        !audit(&core, &owner, "employee.grant_permissions")
            .await
            .is_empty(),
        "hiring with tools is a permission grant"
    );

    let rename = || EmployeePatch {
        title: Some("Lead".into()),
        ..Default::default()
    };
    let system = Actor::System;
    let employee = Actor::Employee(ada);
    for actor in [&system, &employee] {
        assert!(denied(
            core.admin_update_employee(actor, ada, rename()).await
        ));
        assert!(denied(
            core.admin_set_employee_status(actor, ada, EmploymentStatus::Suspended)
                .await
        ));
        assert!(denied(core.admin_retire_employee(actor, ada).await));
        assert!(denied(core.admin_change_manager(actor, ada, None).await));
        assert!(denied(core.admin_move_department(actor, ada, None).await));
    }
    assert_eq!(core.org.get_employee(ada).await.unwrap().title, "Developer");

    core.admin_update_employee(&owner, ada, rename())
        .await
        .unwrap();
    core.admin_set_employee_status(&owner, ada, EmploymentStatus::Suspended)
        .await
        .unwrap();
    core.admin_reinstate_employee(&owner, ada).await.unwrap();
    core.admin_retire_employee(&owner, ada).await.unwrap();
    let updates = audit(&core, &owner, "employee.update").await;
    assert!(
        updates
            .iter()
            .filter(|r| r.outcome == AuditOutcome::Allowed)
            .count()
            >= 3
    );
    assert!(
        audit(&core, &owner, "employee.retire")
            .await
            .iter()
            .any(|r| r.outcome == AuditOutcome::Allowed)
    );
}

#[tokio::test]
async fn provider_accounts_are_managed_by_a_person_and_the_key_stays_out_of_the_trail() {
    let (core, owner, _dir) = world().await;
    let new = || NewAccount {
        provider: ProviderKind::OpenAi,
        display_name: "Main".into(),
        base_url: Some("https://api.example.invalid/v1".into()),
        api_key: Some("sk-very-secret".into()),
        account_group: None,
        priority: None,
        monthly_limit_usd: None,
    };
    assert!(denied(core.admin_add_account(&Actor::System, new()).await));
    assert!(core.gateway.accounts().await.unwrap().is_empty());
    let acc = core.admin_add_account(&owner, new()).await.unwrap();

    let elsewhere = || AccountPatch {
        base_url: Some(Some("https://attacker.example.invalid/v1".into())),
        ..Default::default()
    };
    assert!(denied(
        core.admin_update_account(&Actor::System, acc.id, elsewhere())
            .await
    ));
    // The owner too must give the key for a new server; the failure is recorded.
    assert!(matches!(
        core.admin_update_account(&owner, acc.id, elsewhere()).await,
        Err(CoreError::Invalid(_))
    ));
    let trail = audit(&core, &owner, "account.manage").await;
    assert!(trail.iter().any(|r| r.outcome == AuditOutcome::Failed));
    assert!(trail.iter().any(|r| r.outcome == AuditOutcome::Denied));
    assert!(
        trail
            .iter()
            .all(|r| !r.details.to_string().contains("sk-very-secret")),
        "no key in the audit trail"
    );

    assert!(denied(
        core.admin_remove_account(&Actor::System, acc.id).await
    ));
    assert!(denied(
        core.admin_reset_account_health(&Actor::System, acc.id)
            .await
    ));
    core.admin_remove_account(&owner, acc.id).await.unwrap();
    assert!(core.gateway.accounts().await.unwrap().is_empty());
}
