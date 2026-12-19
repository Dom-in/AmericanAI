//! First run, sign-in, lockout and hash upgrades.

use super::*;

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
