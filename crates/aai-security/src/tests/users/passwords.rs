//! Password changes, resets, recovery and the app lock.

use super::*;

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
