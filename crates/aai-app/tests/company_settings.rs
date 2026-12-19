//! The company safety switches read back as they were set.

use aai_app::AppCore;
use aai_core::CoreError;
use aai_org::NewCompany;
use aai_security::Actor;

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
