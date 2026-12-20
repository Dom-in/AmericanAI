//! Connecting a ChatGPT plan is a person's decision, and the one-time
//! sign-in address never reaches the audit trail. No page is opened and no
//! OpenAI server is contacted.

use aai_app::AppCore;
use aai_core::CoreError;
use aai_core::id::AccountId;
use aai_gateway::chatgpt::FinishPage;
use aai_security::{Actor, AuditOutcome, AuditQuery};
use std::sync::mpsc;

#[tokio::test]
async fn only_a_person_signs_in_and_the_trail_has_no_sign_in_address() {
    let dir = tempfile::tempdir().unwrap();
    let core = AppCore::open_in_memory_at(dir.path()).await.unwrap();
    let authority = core.security.take_session_authority().unwrap();
    authority.bootstrap_owner("Owner", None).await.unwrap();
    let (session, _) = authority.start_unlocked_session().await.unwrap();
    let owner = session.actor();
    core.gateway
        .use_local_chatgpt_server("http://127.0.0.1:9")
        .unwrap();

    let r = core
        .chatgpt_sign_in_with(&Actor::System, None, FinishPage::default(), |_| {
            panic!("the page was opened without permission")
        })
        .await;
    assert!(matches!(r, Err(CoreError::PermissionDenied(_))));
    for r in [
        core.admin_chatgpt_background_use(&Actor::System, AccountId::new(), true)
            .await,
        core.admin_chatgpt_sign_out(&Actor::System, AccountId::new())
            .await
            .map(|_| ()),
    ] {
        assert!(matches!(r, Err(CoreError::PermissionDenied(_))));
    }

    // Twice: an attempt whose page could not be opened does not block the next.
    for _ in 0..2 {
        let (tx, rx) = mpsc::channel();
        let r = core
            .chatgpt_sign_in_with(&owner, None, FinishPage::default(), move |url| {
                tx.send(url).unwrap();
                Err(CoreError::Internal("no browser".into()))
            })
            .await;
        assert!(r.unwrap_err().to_string().contains("no browser"));
        assert!(rx.recv().unwrap().contains("code_challenge="));
    }
    let trail = core
        .security
        .query_audit(
            &owner,
            &AuditQuery {
                action: Some("account.manage".into()),
                ..Default::default()
            },
        )
        .await
        .unwrap()
        .entries;
    assert!(trail.iter().any(|r| r.outcome == AuditOutcome::Failed));
    for r in &trail {
        let text = format!("{} {:?}", r.details, r.reason);
        assert!(!text.contains("code_challenge") && !text.contains("state="));
    }
    assert!(core.gateway.accounts().await.unwrap().is_empty());
}
