//! Who may manage whom, and the last owner.

use super::*;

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
