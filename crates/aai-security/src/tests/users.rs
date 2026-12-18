//! First run, users and roles, password checks, lockout, recovery, app lock.

use super::{OWNER_PW, env, pw, user_pw};
use crate::actor::{Actor, AuthStrength};
use crate::authz::Action;
use crate::error::SecurityError;
use crate::password::{NewCredential, PasswordParams};
use crate::roles::{CompanyScope, Role};
use crate::sessions::AuthMode;
use crate::users::{NewUser, UserStatus};
use crate::{AuditQuery, SecurityService};
use aai_core::id::{CompanyId, EmployeeId};
use chrono::Duration;
use sqlx::Row;
use std::sync::Arc;

/// Every text value of every `security_*` table, to prove what is NOT stored.
async fn dump_security_tables(pool: &sqlx::SqlitePool) -> String {
    let tables: Vec<(String,)> = sqlx::query_as(
        "SELECT name FROM sqlite_master WHERE type = 'table' AND name LIKE 'security_%'",
    )
    .fetch_all(pool)
    .await
    .unwrap();
    assert!(
        tables.len() >= 6,
        "expected the security tables, found {tables:?}"
    );
    let mut out = String::new();
    for (t,) in tables {
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!("SELECT * FROM {t}")))
            .fetch_all(pool)
            .await
            .unwrap();
        for r in rows {
            for i in 0..r.len() {
                if let Ok(Some(s)) = r.try_get::<Option<String>, _>(i) {
                    out.push_str(&s);
                    out.push('\n');
                }
            }
        }
    }
    out
}

#[tokio::test]
async fn first_run_without_password_is_explicitly_unlocked() {
    let e = env().await;
    assert!(e.authority.needs_bootstrap().await.unwrap());
    assert_eq!(e.svc.auth_mode().await.unwrap(), None);
    // No owner yet: there is nothing to start a session for.
    assert!(e.authority.start_unlocked_session().await.is_err());

    let boot = e
        .authority
        .bootstrap_owner("  Olivia  ", None)
        .await
        .unwrap();
    assert_eq!(boot.mode, AuthMode::Unlocked);
    assert!(boot.recovery_code.is_none());
    assert_eq!(boot.owner.role, Role::Owner);
    assert_eq!(boot.owner.display_name, "Olivia");
    assert_eq!(boot.owner.credential, None);
    assert_eq!(e.svc.auth_mode().await.unwrap(), Some(AuthMode::Unlocked));
    assert!(!e.authority.needs_bootstrap().await.unwrap());

    // Still a Session, on the same code path as a password login.
    let (session, token) = e.authority.start_unlocked_session().await.unwrap();
    assert_eq!(session.role(), Role::Owner);
    assert_eq!(session.auth(), AuthStrength::Unlocked);
    assert_eq!(
        e.authority.authenticate(&token).await.unwrap().user_id(),
        boot.owner.id
    );
    let actor = session.actor();
    assert!(actor.is_human());
    // Unlocked sessions are never asked to re-authenticate.
    e.clock.advance_secs(20 * 60);
    let session = e.authority.authenticate(&token).await.unwrap();
    e.svc
        .require(
            &session.actor(),
            Action::PolicyChange,
            &crate::Resource::Policy,
        )
        .await
        .unwrap();

    // Password sign-in does not exist in this mode, and there is no second owner.
    assert!(matches!(
        e.authority
            .login(boot.owner.id, &pw("anything-at-all"))
            .await,
        Err(SecurityError::Denied(_))
    ));
    assert!(matches!(
        e.authority.bootstrap_owner("Mallory", None).await,
        Err(SecurityError::Conflict(_))
    ));
    // Additional users need the app lock.
    let new = NewUser {
        display_name: "Bob".into(),
        role: Role::Member,
        scope: CompanyScope::All,
        credential: NewCredential::password("bob-Passw0rd"),
    };
    assert!(matches!(
        e.svc.create_user(&actor, new).await,
        Err(SecurityError::Conflict(_))
    ));
}

#[tokio::test]
async fn first_run_with_password_locks_the_app_and_stores_nothing_reversible() {
    let e = env().await;
    let boot = e
        .authority
        .bootstrap_owner("Olivia", Some(NewCredential::password(OWNER_PW)))
        .await
        .unwrap();
    assert_eq!(boot.mode, AuthMode::Locked);
    let code = boot.recovery_code.expect("a recovery code is shown once");
    assert_eq!(format!("{code:?}"), "[redacted]");
    assert_eq!(boot.owner.credential, Some(crate::CredentialKind::Password));
    assert!(boot.owner.has_recovery_code);
    assert!(matches!(
        e.authority.start_unlocked_session().await,
        Err(SecurityError::Denied(_))
    ));

    let (_, token) = e
        .authority
        .login(boot.owner.id, &pw(OWNER_PW))
        .await
        .unwrap();
    let dump = dump_security_tables(e.db.pool()).await;
    assert!(dump.contains("$argon2id$v=19$"), "the hash is stored");
    assert!(!dump.contains(OWNER_PW), "the password must not be stored");
    assert!(
        !dump.contains(code.expose().as_str()),
        "the recovery code must not be stored"
    );
    assert!(
        !dump.contains(&code.expose().replace('-', "")),
        "the recovery code must not be stored"
    );
    assert!(
        !dump.contains(token.expose().as_str()),
        "the session token must not be stored"
    );
    let (pw_hash, rec_hash): (String, String) =
        sqlx::query_as("SELECT password_hash, recovery_hash FROM security_users")
            .fetch_one(e.db.pool())
            .await
            .unwrap();
    assert_ne!(
        pw_hash.split('$').nth(4),
        rec_hash.split('$').nth(4),
        "password and recovery code have separate salts"
    );

    // The user as serialised for the UI carries no hash.
    let json = serde_json::to_string(&boot.owner).unwrap();
    assert!(!json.contains("argon2") && !json.contains("hash"), "{json}");
}

#[tokio::test]
async fn wrong_password_and_unknown_user_look_the_same() {
    let e = env().await;
    let (owner, _, _) = e.locked_owner().await;
    let wrong = e
        .authority
        .login(owner.id, &pw("not-the-password"))
        .await
        .unwrap_err();
    let unknown = e
        .authority
        .login(crate::UserId::new(), &pw(OWNER_PW))
        .await
        .unwrap_err();
    assert!(matches!(wrong, SecurityError::InvalidCredentials));
    assert!(matches!(unknown, SecurityError::InvalidCredentials));
    assert_eq!(wrong.to_string(), unknown.to_string());
    assert!(matches!(
        e.authority.login(owner.id, &pw(&"x".repeat(5000))).await,
        Err(SecurityError::InvalidCredentials)
    ));
    // Failed attempts are audited without the attempted password.
    let failed = e
        .svc
        .audit()
        .query(&AuditQuery {
            action: Some("auth.login".into()),
            outcome: Some(crate::AuditOutcome::Failed),
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(failed.entries.len(), 3);
    assert!(
        !dump_security_tables(e.db.pool())
            .await
            .contains("not-the-password")
    );
}

#[tokio::test]
async fn lockout_backs_off_exponentially_and_is_persisted() {
    let e = env().await;
    let (owner, _, _) = e.locked_owner().await;
    let policy = e.svc.policy().await.unwrap().lockout;
    assert_eq!(
        (
            policy.max_attempts,
            policy.base_lock_secs,
            policy.max_lock_secs
        ),
        (5, 30, 900)
    );
    let bad = pw("wrong-password");
    let good = pw(OWNER_PW);

    // Four failures: no lock yet, the right password still works and resets the count.
    for _ in 0..4 {
        assert!(matches!(
            e.authority.login(owner.id, &bad).await,
            Err(SecurityError::InvalidCredentials)
        ));
    }
    e.authority.login(owner.id, &good).await.unwrap();
    assert_eq!(
        e.svc
            .inner
            .users
            .require(owner.id)
            .await
            .unwrap()
            .failed_attempts,
        0
    );

    // Five in a row: locked for 30 seconds from the fifth.
    for _ in 0..5 {
        assert!(matches!(
            e.authority.login(owner.id, &bad).await,
            Err(SecurityError::InvalidCredentials)
        ));
    }
    let locked_at = e.now();
    match e.authority.login(owner.id, &good).await {
        Err(SecurityError::LockedOut { until }) => {
            assert_eq!(until, locked_at + Duration::seconds(30))
        }
        other => panic!("the correct password must not work while locked: {other:?}"),
    }
    // Attempts made while locked are refused without being counted.
    assert!(matches!(
        e.authority.login(owner.id, &bad).await,
        Err(SecurityError::LockedOut { .. })
    ));
    assert_eq!(
        e.svc
            .inner
            .users
            .require(owner.id)
            .await
            .unwrap()
            .failed_attempts,
        5
    );

    // The lock survives a restart: a new service over the same database.
    let restarted = SecurityService::for_tests(
        e.db.clone(),
        e.bus.clone(),
        e.keys.clone(),
        Arc::new(e.clock.clone()),
    );
    let authority = restarted.take_session_authority().unwrap();
    e.clock.advance_secs(29);
    assert!(matches!(
        authority.login(owner.id, &good).await,
        Err(SecurityError::LockedOut { .. })
    ));

    // After 30 seconds one more wrong guess doubles the lock: 60, 120, ... capped at 900.
    e.clock.advance_secs(1);
    let mut expected = 60;
    for _ in 0..7 {
        assert!(matches!(
            e.authority.login(owner.id, &bad).await,
            Err(SecurityError::InvalidCredentials)
        ));
        let at = e.now();
        match e.authority.login(owner.id, &good).await {
            Err(SecurityError::LockedOut { until }) => {
                assert_eq!((until - at).num_seconds(), expected)
            }
            other => panic!("expected a {expected}s lock, got {other:?}"),
        }
        e.clock.advance_secs(expected as u64);
        expected = (expected * 2).min(900);
    }
    assert_eq!(expected, 900);

    // Once the lock has run out the right password works and clears everything.
    e.authority.login(owner.id, &good).await.unwrap();
    let user = e.svc.inner.users.require(owner.id).await.unwrap();
    assert_eq!((user.failed_attempts, user.locked_until), (0, None));
    // Lockouts are in the audit trail as denials.
    let denied = e
        .svc
        .audit()
        .query(&AuditQuery {
            action: Some("auth.login".into()),
            outcome: Some(crate::AuditOutcome::Denied),
            ..Default::default()
        })
        .await
        .unwrap();
    assert!(denied.entries.len() >= 3);
}

#[tokio::test]
async fn parallel_guesses_get_no_extra_attempts() {
    let e = env().await;
    let (owner, _, _) = e.locked_owner().await;
    let mut wrong = 0;
    let mut locked = 0;
    let guesses: Vec<_> = (0..12).map(|i| pw(&format!("guess-number-{i}"))).collect();
    let attempts: Vec<_> = guesses
        .iter()
        .map(|g| e.authority.login(owner.id, g))
        .collect();
    // Polled together on one task: the attempts interleave at every await.
    for r in futures_join(attempts).await {
        match r {
            Err(SecurityError::InvalidCredentials) => wrong += 1,
            Err(SecurityError::LockedOut { .. }) => locked += 1,
            other => panic!("unexpected {other:?}"),
        }
    }
    assert_eq!(wrong + locked, 12);
    assert_eq!(
        (wrong, locked),
        (5, 7),
        "exactly the threshold may be checked; the rest must hit the lock"
    );
}

/// Minimal join without pulling in a dependency: polls all futures to completion.
async fn futures_join<F: std::future::Future>(futs: Vec<F>) -> Vec<F::Output> {
    use std::pin::Pin;
    use std::task::Poll;
    let mut futs: Vec<Pin<Box<F>>> = futs.into_iter().map(Box::pin).collect();
    let mut out: Vec<Option<F::Output>> = futs.iter().map(|_| None).collect();
    std::future::poll_fn(|cx| {
        let mut pending = false;
        for (i, f) in futs.iter_mut().enumerate() {
            if out[i].is_none() {
                match f.as_mut().poll(cx) {
                    Poll::Ready(v) => out[i] = Some(v),
                    Poll::Pending => pending = true,
                }
            }
        }
        if pending {
            Poll::Pending
        } else {
            Poll::Ready(())
        }
    })
    .await;
    out.into_iter().map(|o| o.expect("completed")).collect()
}

#[tokio::test]
async fn hashes_made_with_old_parameters_are_upgraded_at_login() {
    let e = env().await;
    // An "older release" with weaker parameters created the owner.
    let old_params = PasswordParams {
        m_kib: 32,
        t: 1,
        p: 1,
    };
    let old = SecurityService::build(
        e.db.clone(),
        e.bus.clone(),
        e.keys.clone(),
        Arc::new(e.clock.clone()),
        old_params,
    );
    let old_authority = old.take_session_authority().unwrap();
    let boot = old_authority
        .bootstrap_owner("Olivia", Some(NewCredential::password(OWNER_PW)))
        .await
        .unwrap();
    let before = e
        .svc
        .inner
        .users
        .password_hash(boot.owner.id)
        .await
        .unwrap()
        .unwrap();
    assert!(before.contains("m=32,t=1,p=1"), "{before}");

    // A wrong password does not trigger a rehash.
    assert!(
        e.authority
            .login(boot.owner.id, &pw("wrong-password"))
            .await
            .is_err()
    );
    assert_eq!(
        e.svc
            .inner
            .users
            .password_hash(boot.owner.id)
            .await
            .unwrap()
            .unwrap(),
        before
    );

    // The current release verifies the old hash and replaces it.
    e.authority
        .login(boot.owner.id, &pw(OWNER_PW))
        .await
        .unwrap();
    let after = e
        .svc
        .inner
        .users
        .password_hash(boot.owner.id)
        .await
        .unwrap()
        .unwrap();
    assert!(after.contains("m=64,t=1,p=1"), "{after}");
    assert_ne!(before, after);
    // And the upgraded hash keeps working, without further changes.
    e.authority
        .login(boot.owner.id, &pw(OWNER_PW))
        .await
        .unwrap();
    assert_eq!(
        e.svc
            .inner
            .users
            .password_hash(boot.owner.id)
            .await
            .unwrap()
            .unwrap(),
        after
    );
}

#[tokio::test]
async fn roles_limit_who_can_manage_whom() {
    let e = env().await;
    let (owner, owner_session, _) = e.locked_owner().await;
    let o = owner_session.actor();
    let company = CompanyId::new();
    let admin = e.add_user(&o, "Adam", Role::Admin, CompanyScope::All).await;
    let manager = e
        .add_user(&o, "Mona", Role::Manager, CompanyScope::only([company]))
        .await;
    let (admin_session, _) = e.login(&admin).await;
    let (manager_session, _) = e.login(&manager).await;
    let a = admin_session.actor();
    let m = manager_session.actor();

    // Admins create lower roles, not their own rank or above.
    let member = e.add_user(&a, "Mia", Role::Member, CompanyScope::All).await;
    assert_eq!(member.role, Role::Member);
    for role in [Role::Admin, Role::Owner] {
        let new = NewUser {
            display_name: format!("X{role}"),
            role,
            scope: CompanyScope::All,
            credential: NewCredential::password("some-Passw0rd"),
        };
        assert!(matches!(
            e.svc.create_user(&a, new).await,
            Err(SecurityError::RequiresApproval {
                by: Role::Owner,
                ..
            })
        ));
    }
    // An admin cannot promote anyone (or themselves) to admin, nor touch the owner.
    assert!(matches!(
        e.svc
            .set_user_role(&a, member.id, Role::Admin, CompanyScope::All)
            .await,
        Err(SecurityError::RequiresApproval { .. })
    ));
    assert!(matches!(
        e.svc
            .set_user_role(&a, admin.id, Role::Owner, CompanyScope::All)
            .await,
        Err(SecurityError::RequiresApproval { .. })
    ));
    assert!(matches!(
        e.svc.disable_user(&a, owner.id).await,
        Err(SecurityError::RequiresApproval { .. })
    ));
    assert!(matches!(
        e.svc
            .reset_password(&a, owner.id, NewCredential::password("hijack-Passw0rd"))
            .await,
        Err(SecurityError::RequiresApproval { .. })
    ));
    // Managers, AI employees, the system: no user management at all.
    for actor in [m.clone(), Actor::Employee(EmployeeId::new()), Actor::System] {
        let new = NewUser {
            display_name: "Eve".into(),
            role: Role::Viewer,
            scope: CompanyScope::All,
            credential: NewCredential::password("eve-Passw0rd"),
        };
        assert!(
            matches!(
                e.svc.create_user(&actor, new).await,
                Err(SecurityError::Denied(_))
            ),
            "{actor:?}"
        );
        assert!(matches!(
            e.svc
                .set_user_role(&actor, member.id, Role::Owner, CompanyScope::All)
                .await,
            Err(SecurityError::Denied(_))
        ));
    }
    assert_eq!(e.svc.list_users(&m).await.unwrap().len(), 4);
    assert!(matches!(
        e.svc.list_users(&Actor::Employee(EmployeeId::new())).await,
        Err(SecurityError::Denied(_))
    ));

    // Shape rules.
    let bad_scope = NewUser {
        display_name: "Max".into(),
        role: Role::Manager,
        scope: CompanyScope::All,
        credential: NewCredential::password("max-Passw0rd"),
    };
    assert!(matches!(
        e.svc.create_user(&o, bad_scope).await,
        Err(SecurityError::Invalid(_))
    ));
    let dup = NewUser {
        display_name: " mia ".into(),
        role: Role::Viewer,
        scope: CompanyScope::All,
        credential: NewCredential::password("mia-Passw0rd2"),
    };
    assert!(matches!(
        e.svc.create_user(&o, dup).await,
        Err(SecurityError::Conflict(_))
    ));
    let weak = NewUser {
        display_name: "Wes".into(),
        role: Role::Viewer,
        scope: CompanyScope::All,
        credential: NewCredential::password("short"),
    };
    assert!(matches!(
        e.svc.create_user(&o, weak).await,
        Err(SecurityError::Invalid(_))
    ));

    // The scope is stored and comes back on the session.
    assert_eq!(manager_session.scope(), &CompanyScope::only([company]));
    // Every change is in the audit trail, with the human who made it.
    let page = e
        .svc
        .audit()
        .query(&AuditQuery {
            action: Some("user.manage".into()),
            ..Default::default()
        })
        .await
        .unwrap();
    assert!(
        page.entries
            .iter()
            .any(|r| r.outcome == crate::AuditOutcome::Allowed
                && r.actor.id() == Some(admin.id.to_string().as_str()))
    );
    assert!(
        page.entries
            .iter()
            .any(|r| r.outcome == crate::AuditOutcome::Denied
                && r.actor.kind() == crate::ActorKind::Employee)
    );
    assert!(
        page.entries
            .iter()
            .any(|r| r.outcome == crate::AuditOutcome::Failed),
        "the duplicate name is recorded as a failure"
    );
}

#[tokio::test]
async fn the_last_owner_cannot_be_removed_and_changes_end_sessions() {
    let e = env().await;
    let (owner, owner_session, owner_token) = e.locked_owner().await;
    let o = owner_session.actor();
    assert!(matches!(
        e.svc.disable_user(&o, owner.id).await,
        Err(SecurityError::Conflict(_))
    ));
    assert!(matches!(
        e.svc
            .set_user_role(&o, owner.id, Role::Admin, CompanyScope::All)
            .await,
        Err(SecurityError::Conflict(_))
    ));

    let second = e
        .add_user(&o, "Oscar", Role::Owner, CompanyScope::All)
        .await;
    let member = e.add_user(&o, "Mia", Role::Member, CompanyScope::All).await;
    let (_, member_token) = e.login(&member).await;

    // A role change takes effect at once: the member's session ends.
    let promoted = e
        .svc
        .set_user_role(&o, member.id, Role::Manager, CompanyScope::only([]))
        .await
        .unwrap();
    assert_eq!(promoted.role, Role::Manager);
    assert!(matches!(
        e.authority.authenticate(&member_token).await,
        Err(SecurityError::SessionInvalid(_))
    ));
    let (session, member_token) = e.login(&promoted).await;
    assert_eq!(session.role(), Role::Manager);

    // Disabling ends sessions and blocks sign-in; enabling restores it.
    let disabled = e.svc.disable_user(&o, member.id).await.unwrap();
    assert_eq!(disabled.status, UserStatus::Disabled);
    assert!(matches!(
        e.authority.authenticate(&member_token).await,
        Err(SecurityError::SessionInvalid(_))
    ));
    assert!(matches!(
        e.authority.login(member.id, &pw(&user_pw("Mia"))).await,
        Err(SecurityError::InvalidCredentials)
    ));
    assert!(
        e.authority
            .login_candidates()
            .await
            .unwrap()
            .iter()
            .all(|c| c.id != member.id)
    );
    e.svc.enable_user(&o, member.id).await.unwrap();
    e.authority
        .login(member.id, &pw(&user_pw("Mia")))
        .await
        .unwrap();

    // With a second owner the first one can step down; their session ends too.
    e.svc
        .set_user_role(&o, owner.id, Role::Admin, CompanyScope::All)
        .await
        .unwrap();
    assert!(matches!(
        e.authority.authenticate(&owner_token).await,
        Err(SecurityError::SessionInvalid(_))
    ));
    assert_eq!(
        e.svc.inner.users.require(second.id).await.unwrap().role,
        Role::Owner
    );
}

#[tokio::test]
async fn passwords_can_be_changed_reset_and_recovered() {
    let e = env().await;
    let boot = e
        .authority
        .bootstrap_owner("Olivia", Some(NewCredential::password(OWNER_PW)))
        .await
        .unwrap();
    let owner = boot.owner;
    let code = boot.recovery_code.unwrap();
    let (session, token) = e.authority.login(owner.id, &pw(OWNER_PW)).await.unwrap();
    let (_, other_token) = e.authority.login(owner.id, &pw(OWNER_PW)).await.unwrap();

    // Changing one's own password needs the current one.
    let err = e
        .svc
        .change_own_password(
            &session,
            &pw("not-current"),
            NewCredential::password("new-Passw0rd-1"),
        )
        .await
        .unwrap_err();
    assert!(matches!(err, SecurityError::InvalidCredentials));
    assert!(matches!(
        e.svc
            .change_own_password(&session, &pw(OWNER_PW), NewCredential::password("weak"))
            .await,
        Err(SecurityError::Invalid(_))
    ));
    e.svc
        .change_own_password(
            &session,
            &pw(OWNER_PW),
            NewCredential::password("new-Passw0rd-1"),
        )
        .await
        .unwrap();
    assert!(
        e.authority.authenticate(&token).await.is_ok(),
        "the session that changed the password stays"
    );
    assert!(
        e.authority.authenticate(&other_token).await.is_err(),
        "other sessions end"
    );
    assert!(e.authority.login(owner.id, &pw(OWNER_PW)).await.is_err());
    e.authority
        .login(owner.id, &pw("new-Passw0rd-1"))
        .await
        .unwrap();

    // Forgotten password: a wrong code fails (and counts), the right one works once.
    let wrong = e
        .authority
        .recover_with_code(
            owner.id,
            "AAAAA-BBBBB-CCCCC-DDDDD-EEEEE-F",
            NewCredential::password("recovered-Passw0rd"),
        )
        .await;
    assert!(matches!(wrong, Err(SecurityError::InvalidCredentials)));
    assert_eq!(
        e.svc
            .inner
            .users
            .require(owner.id)
            .await
            .unwrap()
            .failed_attempts,
        1
    );
    let typed_loosely = code.expose().to_lowercase().replace('-', " ");
    let next_code = e
        .authority
        .recover_with_code(
            owner.id,
            &typed_loosely,
            NewCredential::password("recovered-Passw0rd"),
        )
        .await
        .unwrap();
    assert!(
        e.authority.authenticate(&token).await.is_err(),
        "recovery ends every session"
    );
    assert!(
        e.authority
            .login(owner.id, &pw("new-Passw0rd-1"))
            .await
            .is_err()
    );
    let (session, _) = e
        .authority
        .login(owner.id, &pw("recovered-Passw0rd"))
        .await
        .unwrap();
    // The used code is dead; the replacement works.
    assert!(
        e.authority
            .recover_with_code(
                owner.id,
                code.expose(),
                NewCredential::password("again-Passw0rd-2")
            )
            .await
            .is_err()
    );
    assert_ne!(next_code.expose(), code.expose());
    e.authority
        .recover_with_code(
            owner.id,
            next_code.expose(),
            NewCredential::password("again-Passw0rd-2"),
        )
        .await
        .unwrap();
    drop(session);

    // An administrator resets another user's password: no recovery code is left behind.
    let (session, _) = e
        .authority
        .login(owner.id, &pw("again-Passw0rd-2"))
        .await
        .unwrap();
    let o = session.actor();
    let member = e.add_user(&o, "Mia", Role::Member, CompanyScope::All).await;
    let (_, member_token) = e.login(&member).await;
    e.svc
        .reset_password(&o, member.id, NewCredential::pin("407193"))
        .await
        .unwrap();
    assert!(e.authority.authenticate(&member_token).await.is_err());
    assert!(
        e.authority
            .login(member.id, &pw(&user_pw("Mia")))
            .await
            .is_err()
    );
    let (s, _) = e.authority.login(member.id, &pw("407193")).await.unwrap();
    assert_eq!(
        e.svc
            .get_user(&s.actor(), member.id)
            .await
            .unwrap()
            .credential,
        Some(crate::CredentialKind::Pin)
    );
    // A user without a recovery code cannot recover with anything.
    assert!(
        e.authority
            .recover_with_code(member.id, "", NewCredential::password("whatever-Passw0rd"))
            .await
            .is_err()
    );

    // A fresh code can be issued with the current password.
    assert!(
        e.svc
            .new_recovery_code(&session, &pw("nope-nope"))
            .await
            .is_err()
    );
    let issued = e
        .svc
        .new_recovery_code(&session, &pw("again-Passw0rd-2"))
        .await
        .unwrap();
    e.authority
        .recover_with_code(
            owner.id,
            issued.expose(),
            NewCredential::password("final-Passw0rd-3"),
        )
        .await
        .unwrap();

    // None of the passwords, PINs or codes used above reached the database.
    let dump = dump_security_tables(e.db.pool()).await;
    for secret in [
        OWNER_PW,
        "new-Passw0rd-1",
        "recovered-Passw0rd",
        "again-Passw0rd-2",
        "final-Passw0rd-3",
        "not-current",
        "nope-nope",
    ] {
        assert!(!dump.contains(secret), "{secret} leaked into the database");
    }
    for c in [&code, &next_code, &issued] {
        assert!(
            !dump.contains(c.expose().as_str()) && !dump.contains(&c.expose().replace('-', ""))
        );
    }
}

#[tokio::test]
async fn the_app_lock_can_be_switched_on_and_off_by_the_owner_only() {
    let e = env().await;
    e.authority.bootstrap_owner("Olivia", None).await.unwrap();
    let (session, token) = e.authority.start_unlocked_session().await.unwrap();

    // On: password set, recovery code issued, every session ends.
    assert!(matches!(
        e.svc
            .enable_app_lock(&session, NewCredential::pin("123456"))
            .await,
        Err(SecurityError::Invalid(_))
    ));
    let code = e
        .svc
        .enable_app_lock(&session, NewCredential::password(OWNER_PW))
        .await
        .unwrap();
    assert_eq!(code.expose().len(), 31);
    assert_eq!(e.svc.auth_mode().await.unwrap(), Some(AuthMode::Locked));
    assert!(e.authority.authenticate(&token).await.is_err());
    assert!(e.authority.start_unlocked_session().await.is_err());
    let (session, token) = e
        .authority
        .login(session.user_id(), &pw(OWNER_PW))
        .await
        .unwrap();
    assert!(matches!(
        e.svc
            .enable_app_lock(&session, NewCredential::password(OWNER_PW))
            .await,
        Err(SecurityError::Conflict(_))
    ));

    // Off: not while other users exist, not for an admin, not with a stale password check.
    let admin = e
        .add_user(&session.actor(), "Adam", Role::Admin, CompanyScope::All)
        .await;
    assert!(matches!(
        e.svc.disable_app_lock(&session).await,
        Err(SecurityError::Conflict(_))
    ));
    let (admin_session, _) = e.login(&admin).await;
    assert!(matches!(
        e.svc.disable_app_lock(&admin_session).await,
        Err(SecurityError::Denied(_))
    ));
    e.svc
        .disable_user(&session.actor(), admin.id)
        .await
        .unwrap();
    e.clock.advance_secs(6 * 60);
    let session = e.authority.authenticate(&token).await.unwrap();
    assert!(matches!(
        e.svc.disable_app_lock(&session).await,
        Err(SecurityError::RequiresReauth)
    ));
    let session = e
        .authority
        .reauthenticate(&token, &pw(OWNER_PW))
        .await
        .unwrap();
    e.svc.disable_app_lock(&session).await.unwrap();
    assert_eq!(e.svc.auth_mode().await.unwrap(), Some(AuthMode::Unlocked));
    assert!(e.authority.authenticate(&token).await.is_err());
    let (session, _) = e.authority.start_unlocked_session().await.unwrap();
    assert_eq!(session.auth(), AuthStrength::Unlocked);
    let (hash, rec): (Option<String>, Option<String>) = sqlx::query_as(
        "SELECT password_hash, recovery_hash FROM security_users WHERE role = 'owner'",
    )
    .fetch_one(e.db.pool())
    .await
    .unwrap();
    assert_eq!(
        (hash, rec),
        (None, None),
        "no credential is kept in unlocked mode"
    );
}
