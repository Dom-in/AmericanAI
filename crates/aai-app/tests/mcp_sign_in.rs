//! Browser sign-in through the application: only a person decides it, and
//! the audit trail names the service but holds no secret. The flow itself is
//! tested in aai-mcp against a local fake.

use aai_app::AppCore;
use aai_app::extensions::mcp::NewServerInput;
use aai_app::extensions::mcp_sign_in::{AnswerPage, OAuthError, OwnClient};
use aai_core::CoreError;
use aai_security::{Actor, AuditOutcome, AuditQuery};

#[tokio::test]
async fn only_a_person_signs_in_and_the_trail_holds_no_secret() {
    let dir = tempfile::tempdir().unwrap();
    let core = AppCore::open_in_memory_at(dir.path()).await.unwrap();
    let authority = core.security.take_session_authority().unwrap();
    authority.bootstrap_owner("Owner", None).await.unwrap();
    let (session, _) = authority.start_unlocked_session().await.unwrap();
    let owner = session.actor();
    let remote = NewServerInput::Remote {
        name: "Issues".into(),
        // Nothing listens here: every attempt fails before a page is opened.
        url: "http://127.0.0.1:9/mcp".into(),
    };
    let added = core.mcp_server_add(&owner, remote).await.unwrap();
    let id = added.server.id;
    assert!(added.can_sign_in);
    assert!(added.sign_in.is_none());

    let never = |_: &str| -> Result<(), OAuthError> { panic!("the browser was opened") };
    let client = |id: &str| {
        Some(OwnClient {
            id: id.into(),
            secret: Some("very-secret-value".into()),
        })
    };
    let attempt = |actor: Actor, client: Option<OwnClient>| {
        let core = &core;
        async move {
            let issuer = "https://auth.example.com".to_string();
            let host = "auth.example.com".to_string();
            core.mcp_sign_in(
                &actor,
                id,
                issuer,
                host,
                client,
                AnswerPage::default(),
                &never,
            )
            .await
        }
    };
    let refused = attempt(Actor::System, client("app")).await;
    assert!(matches!(refused, Err(CoreError::PermissionDenied(_))));
    assert!(matches!(
        core.mcp_sign_in_plan(&Actor::System, id).await,
        Err(CoreError::PermissionDenied(_))
    ));
    assert!(matches!(
        core.mcp_sign_out(&Actor::System, id).await,
        Err(CoreError::PermissionDenied(_))
    ));
    assert!(matches!(
        attempt(owner.clone(), client(" ")).await,
        Err(CoreError::Invalid(_))
    ));
    assert!(attempt(owner.clone(), client("app")).await.is_err());
    assert!(core.mcp_sign_out(&owner, id).await.unwrap().is_none());

    let entries = core
        .security
        .audit()
        .query(&AuditQuery {
            action: Some("mcp_server.install".into()),
            ..Default::default()
        })
        .await
        .unwrap()
        .entries;
    let trail = serde_json::to_string(&entries).unwrap();
    assert!(trail.contains("https://auth.example.com"));
    assert!(!trail.contains("very-secret-value"));
    assert!(entries.iter().any(|e| e.outcome == AuditOutcome::Failed));
}
