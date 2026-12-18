//! Sessions: tokens, expiry, revocation, re-authentication, the authority.

use super::{OWNER_PW, env, pw};
use crate::authz::{Action, Decision, Resource};
use crate::error::SecurityError;
use crate::roles::{CompanyScope, Role};
use crate::secret::Secret;
use crate::{AuditQuery, SecurityPolicy};

#[tokio::test]
async fn the_authority_is_handed_out_exactly_once() {
    let e = env().await; // `env` took it
    assert!(e.svc.take_session_authority().is_none());
    assert!(
        e.svc.clone().take_session_authority().is_none(),
        "clones share the flag"
    );
}

#[tokio::test]
async fn tokens_are_random_and_only_their_digest_is_stored() {
    let e = env().await;
    let (owner, session, token) = e.locked_owner().await;
    let (_, token2) = e.authority.login(owner.id, &pw(OWNER_PW)).await.unwrap();
    assert_ne!(token.expose(), token2.expose());
    assert_eq!(token.expose().len(), 43, "32 random bytes, base64url");
    assert_eq!(format!("{token:?}"), "[redacted]");

    let rows: Vec<(String, String)> =
        sqlx::query_as("SELECT id, token_hash FROM security_sessions")
            .fetch_all(e.db.pool())
            .await
            .unwrap();
    assert_eq!(rows.len(), 2);
    for (_, digest) in &rows {
        assert_eq!(digest.len(), 64);
        assert!(digest.bytes().all(|b| b.is_ascii_hexdigit()));
        assert_ne!(digest, token.expose());
    }
    // The session as serialised for the UI does not carry the token either.
    let json = serde_json::to_string(&session).unwrap();
    assert!(!json.contains(token.expose().as_str()));

    let s = e.authority.authenticate(&token).await.unwrap();
    assert_eq!(
        (s.id(), s.user_id(), s.role()),
        (session.id(), owner.id, Role::Owner)
    );
    for bad in [
        "",
        "not-a-token",
        &token.expose()[..42],
        &format!("{}x", token.expose()),
    ] {
        let err = e
            .authority
            .authenticate(&Secret::new(bad.to_string()))
            .await
            .unwrap_err();
        assert!(matches!(err, SecurityError::SessionInvalid(_)), "{bad:?}");
    }
    // The session id is not a credential.
    assert!(
        e.authority
            .authenticate(&Secret::new(session.id().to_string()))
            .await
            .is_err()
    );
}

#[tokio::test]
async fn sessions_expire_when_idle_and_use_keeps_them_alive() {
    let e = env().await;
    let (_, session, token) = e.locked_owner().await;
    let p = SecurityPolicy::default().session;
    assert_eq!(
        (p.idle_timeout_secs, p.absolute_timeout_secs),
        (1800, 43200)
    );
    assert_eq!(
        session.expires_at(),
        e.now() + chrono::Duration::seconds(1800)
    );

    // One second short of the idle limit: alive, and the use pushes expiry out.
    e.clock.advance_secs(1799);
    let s = e.authority.authenticate(&token).await.unwrap();
    assert_eq!(s.expires_at(), e.now() + chrono::Duration::seconds(1800));
    e.clock.advance_secs(1799);
    e.authority.authenticate(&token).await.unwrap();

    // Exactly the idle limit without use: expired, and it stays expired.
    e.clock.advance_secs(1800);
    assert!(matches!(
        e.authority.authenticate(&token).await,
        Err(SecurityError::SessionInvalid(_))
    ));
    e.clock.advance_secs(1);
    assert!(e.authority.authenticate(&token).await.is_err());
    let info = e
        .svc
        .inner
        .sessions
        .get_info(session.id())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(info.revoke_reason.as_deref(), Some("expired (idle)"));
}

#[tokio::test]
async fn sessions_end_at_the_absolute_limit_however_busy() {
    let e = env().await;
    let (_, session, token) = e.locked_owner().await;
    // Use it every 10 minutes for 11 h 50 min.
    for _ in 0..71 {
        e.clock.advance_secs(600);
        let s = e.authority.authenticate(&token).await.unwrap();
        assert!(
            s.expires_at() <= session.created_at() + chrono::Duration::seconds(43200),
            "expiry never passes the absolute limit"
        );
    }
    e.clock.advance_secs(599);
    e.authority.authenticate(&token).await.unwrap();
    e.clock.advance_secs(1);
    assert!(matches!(
        e.authority.authenticate(&token).await,
        Err(SecurityError::SessionInvalid(_))
    ));
    let info = e
        .svc
        .inner
        .sessions
        .get_info(session.id())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        info.revoke_reason.as_deref(),
        Some("expired (absolute limit)")
    );
}

#[tokio::test]
async fn policy_changes_to_timeouts_apply_to_existing_sessions() {
    let e = env().await;
    let (_, session, token) = e.locked_owner().await;
    let mut policy = e.svc.policy().await.unwrap();
    policy.session.idle_timeout_secs = 120;
    e.svc
        .set_policy(&session.actor(), policy, "shorter idle timeout")
        .await
        .unwrap();
    e.clock.advance_secs(119);
    e.authority.authenticate(&token).await.unwrap();
    e.clock.advance_secs(120);
    assert!(e.authority.authenticate(&token).await.is_err());
}

#[tokio::test]
async fn revocation_is_immediate_even_for_an_actor_already_in_hand() {
    let e = env().await;
    let (owner, session, token) = e.locked_owner().await;
    let (session2, token2) = e.authority.login(owner.id, &pw(OWNER_PW)).await.unwrap();
    let (_, token3) = e.authority.login(owner.id, &pw(OWNER_PW)).await.unwrap();
    let stashed = session2.actor();
    assert_eq!(
        e.svc
            .authorize(&stashed, Action::TaskView, &Resource::App)
            .await
            .unwrap(),
        Decision::Allow
    );

    // Revoke one.
    e.svc
        .revoke_session(&session.actor(), session2.id())
        .await
        .unwrap();
    assert!(matches!(
        e.authority.authenticate(&token2).await,
        Err(SecurityError::SessionInvalid(_))
    ));
    assert!(e.authority.authenticate(&token).await.is_ok());
    // The actor made from the revoked session is refused by the service...
    assert!(matches!(
        e.svc
            .authorize(&stashed, Action::TaskView, &Resource::App)
            .await
            .unwrap(),
        Decision::Deny { .. }
    ));
    assert!(matches!(
        e.svc
            .set_policy(&stashed, SecurityPolicy::default(), "x")
            .await,
        Err(SecurityError::Denied(_))
    ));
    // ...but may still stop everything.
    assert_eq!(
        e.svc
            .authorize(&stashed, Action::EmergencyStop, &Resource::App)
            .await
            .unwrap(),
        Decision::Allow
    );

    // Revoke all ("sign out everywhere").
    assert_eq!(
        e.svc
            .revoke_user_sessions(&session.actor(), owner.id)
            .await
            .unwrap(),
        2
    );
    for t in [&token, &token3] {
        assert!(e.authority.authenticate(t).await.is_err());
    }
    assert!(
        e.svc
            .list_sessions(&session.actor(), Some(owner.id), true)
            .await
            .is_err(),
        "a revoked session lists nothing"
    );

    // Logout ends one session and is idempotent.
    let (s, t) = e.authority.login(owner.id, &pw(OWNER_PW)).await.unwrap();
    assert_eq!(
        e.svc
            .list_sessions(&s.actor(), Some(owner.id), true)
            .await
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        e.svc
            .list_sessions(&s.actor(), Some(owner.id), false)
            .await
            .unwrap()
            .len(),
        4
    );
    e.authority.logout(&t).await.unwrap();
    e.authority.logout(&t).await.unwrap();
    assert!(e.authority.authenticate(&t).await.is_err());
    let logouts = e
        .svc
        .audit()
        .query(&AuditQuery {
            action: Some("auth.logout".into()),
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(logouts.entries.len(), 1);
}

#[tokio::test]
async fn users_end_their_own_sessions_but_not_other_peoples() {
    let e = env().await;
    let (owner, owner_session, owner_token) = e.locked_owner().await;
    let o = owner_session.actor();
    let mia = e.add_user(&o, "Mia", Role::Member, CompanyScope::All).await;
    let (mia_session, mia_token) = e.login(&mia).await;
    let (mia_session2, _) = e.login(&mia).await;
    let m = mia_session.actor();

    assert!(matches!(
        e.svc.revoke_session(&m, owner_session.id()).await,
        Err(SecurityError::Denied(_))
    ));
    assert!(matches!(
        e.svc.revoke_user_sessions(&m, owner.id).await,
        Err(SecurityError::Denied(_))
    ));
    assert!(matches!(
        e.svc.list_sessions(&m, None, true).await,
        Err(SecurityError::Denied(_))
    ));
    assert!(e.authority.authenticate(&owner_token).await.is_ok());

    e.svc.revoke_session(&m, mia_session2.id()).await.unwrap();
    assert_eq!(
        e.svc
            .list_sessions(&m, Some(mia.id), true)
            .await
            .unwrap()
            .len(),
        1
    );
    // The owner can end the member's.
    e.svc.revoke_session(&o, mia_session.id()).await.unwrap();
    assert!(e.authority.authenticate(&mia_token).await.is_err());
}

#[tokio::test]
async fn sensitive_actions_need_a_recent_password_check() {
    let e = env().await;
    let (_, _, token) = e.locked_owner().await;
    let window = SecurityPolicy::default().session.reauth_window_secs;
    assert_eq!(window, 300);

    // Inside the window: allowed.
    e.clock.advance_secs(window);
    let s = e.authority.authenticate(&token).await.unwrap();
    assert_eq!(
        e.svc
            .authorize(&s.actor(), Action::PolicyChange, &Resource::Policy)
            .await
            .unwrap(),
        Decision::Allow
    );

    // One second later: the sensitive action needs the password again; ordinary work does not.
    e.clock.advance_secs(1);
    let s = e.authority.authenticate(&token).await.unwrap();
    let a = s.actor();
    assert_eq!(
        e.svc
            .authorize(&a, Action::PolicyChange, &Resource::Policy)
            .await
            .unwrap(),
        Decision::RequiresReauth
    );
    assert_eq!(
        e.svc
            .authorize(&a, Action::AccountManage, &Resource::Account(None))
            .await
            .unwrap(),
        Decision::RequiresReauth
    );
    assert_eq!(
        e.svc
            .authorize(&a, Action::CompanyCreate, &Resource::App)
            .await
            .unwrap(),
        Decision::Allow
    );
    assert!(matches!(
        e.svc.set_policy(&a, SecurityPolicy::default(), "x").await,
        Err(SecurityError::RequiresReauth)
    ));

    // A wrong password does not open the window (and counts towards lockout).
    assert!(matches!(
        e.authority
            .reauthenticate(&token, &pw("wrong-password"))
            .await,
        Err(SecurityError::InvalidCredentials)
    ));
    let s = e.authority.authenticate(&token).await.unwrap();
    assert_eq!(
        e.svc
            .authorize(&s.actor(), Action::PolicyChange, &Resource::Policy)
            .await
            .unwrap(),
        Decision::RequiresReauth
    );
    assert_eq!(
        e.svc
            .inner
            .users
            .require(s.user_id())
            .await
            .unwrap()
            .failed_attempts,
        1
    );

    // The right one does. The actor from before the check is still stale: a new one is needed.
    let s = e
        .authority
        .reauthenticate(&token, &pw(OWNER_PW))
        .await
        .unwrap();
    assert_eq!(s.last_auth_at(), e.now());
    assert_eq!(
        e.svc
            .authorize(&s.actor(), Action::PolicyChange, &Resource::Policy)
            .await
            .unwrap(),
        Decision::Allow
    );
    assert_eq!(
        e.svc
            .authorize(&a, Action::PolicyChange, &Resource::Policy)
            .await
            .unwrap(),
        Decision::RequiresReauth
    );

    // Re-authentication cannot revive a dead session.
    e.clock.advance_secs(1800);
    assert!(matches!(
        e.authority.reauthenticate(&token, &pw(OWNER_PW)).await,
        Err(SecurityError::SessionInvalid(_))
    ));

    let audited = e
        .svc
        .audit()
        .query(&AuditQuery {
            action: Some("auth.reauth".into()),
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(audited.entries.len(), 2, "one failed, one allowed");
}
