//! The company safety switches read back as they were set, and a looser
//! import permission is accepted only by a verified person, on the record.

use aai_app::AppCore;
use aai_core::{ApprovalPolicy, CoreError};
use aai_org::{CompanyPolicy, NewCompany};
use aai_security::{Actor, AuditQuery};

/// The owner's session, as the desktop opens it at startup.
async fn owner(core: &AppCore) -> Actor {
    let authority = core.security.take_session_authority().unwrap();
    if authority.needs_bootstrap().await.unwrap() {
        authority.bootstrap_owner("Owner", None).await.unwrap();
    }
    authority.start_unlocked_session().await.unwrap().0.actor()
}

#[tokio::test]
async fn safety_switches_read_back_what_was_set() {
    let core = AppCore::open_in_memory().await.unwrap();
    let actor = owner(&core).await;
    let company = core
        .org
        .create_company(NewCompany::named("Acme"))
        .await
        .unwrap()
        .id;

    let s = core.company_safety_settings(company).await.unwrap();
    assert!(
        !s.allow_unpriced && !s.forbid_standing_grants,
        "both off by default"
    );

    core.budget
        .set_allow_unpriced(company, true, &actor)
        .await
        .unwrap();
    core.grants
        .set_forbid_standing(&actor, company, true, "policy review")
        .await
        .unwrap();
    let s = core.company_safety_settings(company).await.unwrap();
    assert!(s.allow_unpriced && s.forbid_standing_grants);

    let unknown = aai_core::id::CompanyId::new();
    assert!(matches!(
        core.company_safety_settings(unknown).await,
        Err(CoreError::NotFound { .. })
    ));
}

#[tokio::test]
async fn a_looser_import_permission_is_accepted_by_a_person_and_audited() {
    let core = AppCore::open_in_memory().await.unwrap();
    let actor = owner(&core).await;
    let mut nc = NewCompany::named("Loose Co");
    nc.policy = CompanyPolicy {
        approval_policy: ApprovalPolicy::AllowWithinLimits,
        ..CompanyPolicy::default()
    };
    let company = core.org.create_company(nc).await.unwrap().id;
    let text =
        aai_bundle::to_json(&core.bundle.export_company(company).await.unwrap().bundle).unwrap();
    let mut plan = core.bundle.preview_text(&text).await.unwrap();
    let id = "company.approval_policy";
    assert!(
        plan.permission_changes
            .iter()
            .any(|c| c.id == id && !c.accepted)
    );

    // Nobody but a person may accept, and nothing changes when refused.
    let refused = core
        .accept_import_permission(&Actor::System, &mut plan, id)
        .await;
    assert!(matches!(refused, Err(CoreError::PermissionDenied(_))));
    assert!(plan.permission_changes.iter().all(|c| !c.accepted));

    // Unknown ids are refused without touching the audit trail.
    assert!(matches!(
        core.accept_import_permission(&actor, &mut plan, "nope")
            .await,
        Err(CoreError::NotFound { .. })
    ));

    let accepted = core
        .accept_import_permission(&actor, &mut plan, id)
        .await
        .unwrap();
    assert!(accepted.accepted);
    assert!(
        plan.permission_changes
            .iter()
            .any(|c| c.id == id && c.accepted)
    );

    let rows = core
        .security
        .audit()
        .query(&AuditQuery::default())
        .await
        .unwrap();
    assert!(
        rows.entries
            .iter()
            .any(|r| r.details["bundle_permission_accepted"] == id),
        "the acceptance is on the audit trail"
    );
}
