//! MCP servers and skills through the application: every step is a
//! person's audited decision, and a grant needs both the company and the
//! employee.

use aai_app::AppCore;
use aai_app::extensions::grants::ExtensionKind;
use aai_app::extensions::mcp::NewServerInput;
use aai_core::CoreError;
use aai_mcp::{TrustLevel, WorkforceState};
use aai_org::{NewCompany, NewEmployee, RoleKind};
use std::collections::BTreeMap;

async fn world() -> (AppCore, aai_security::Actor, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let core = AppCore::open_in_memory_at(dir.path()).await.unwrap();
    let authority = core.security.take_session_authority().unwrap();
    authority.bootstrap_owner("Owner", None).await.unwrap();
    let (session, _) = authority.start_unlocked_session().await.unwrap();
    (core, session.actor(), dir)
}

async fn company(core: &AppCore) -> aai_core::id::CompanyId {
    let new = NewCompany::named("Studio");
    core.org.create_company(new).await.unwrap().id
}

#[tokio::test]
async fn a_server_is_untrusted_until_the_owner_says_otherwise_and_every_step_is_audited() {
    let (core, owner, _dir) = world().await;
    let system = aai_security::Actor::System;
    let remote = || NewServerInput::Remote {
        name: "Issues".into(),
        url: "http://127.0.0.1:9/mcp".into(),
    };
    assert!(matches!(
        core.mcp_server_add(&system, remote()).await,
        Err(CoreError::PermissionDenied(_))
    ));
    let added = core.mcp_server_add(&owner, remote()).await.unwrap();
    let id = added.server.id;
    assert_eq!(added.server.trust, TrustLevel::Untrusted);
    assert_eq!(added.workforce.state, WorkforceState::NotApproved);
    assert!(
        added
            .workforce
            .blockers
            .iter()
            .any(|b| b.contains("untrusted")),
        "{:?}",
        added.workforce.blockers
    );
    assert_eq!(added.permission, format!("mcp.{}", added.server.slug));

    // Untrusted: cannot be approved for employees.
    let hash = added.workforce.tool_list_hash.clone();
    assert!(
        core.mcp_approve_for_employees(&owner, id, &hash, BTreeMap::new())
            .await
            .is_err()
    );
    core.mcp_update_server(&owner, id, Some(TrustLevel::Standard), None, None)
        .await
        .unwrap();
    let approved = core
        .mcp_approve_for_employees(&owner, id, &hash, BTreeMap::new())
        .await
        .unwrap();
    assert_eq!(approved.workforce.state, WorkforceState::Approved);
    assert!(approved.workforce.blockers.is_empty());

    // A hash the owner was not shown is refused.
    assert!(matches!(
        core.mcp_approve_for_employees(&owner, id, "not-the-hash", BTreeMap::new())
            .await,
        Err(CoreError::Conflict(_))
    ));

    let revoked = core.mcp_revoke_for_employees(&owner, id).await.unwrap();
    assert_eq!(revoked.workforce.state, WorkforceState::NotApproved);
    assert!(!core.mcp_open(id));
    core.mcp_server_remove(&owner, id).await.unwrap();
    assert!(core.mcp_servers().await.unwrap().is_empty());

    let q = |outcome| aai_security::AuditQuery {
        action: Some("mcp_server.install".into()),
        outcome: Some(outcome),
        ..Default::default()
    };
    let denied = core
        .security
        .audit()
        .query(&q(aai_security::AuditOutcome::Denied))
        .await
        .unwrap()
        .entries;
    assert_eq!(denied.len(), 1);
    let failed = core
        .security
        .audit()
        .query(&q(aai_security::AuditOutcome::Failed))
        .await
        .unwrap()
        .entries;
    assert_eq!(failed.len(), 2, "untrusted approval and the wrong hash");
}

#[tokio::test]
async fn a_skill_reaches_an_employee_only_with_both_grants() {
    let (core, owner, _dir) = world().await;
    let company = core
        .org
        .create_company(NewCompany::named("Studio"))
        .await
        .unwrap()
        .id;
    let ada = core
        .org
        .hire_employee(NewEmployee::new(
            company,
            "Ada",
            "Writer",
            RoleKind::Specialist,
        ))
        .await
        .unwrap()
        .id;

    let packages = core.skill_packages().await.unwrap();
    assert!(
        packages
            .iter()
            .any(|p| p.package.first_party && !p.skills.is_empty()),
        "the built-in skills are installed"
    );
    let grants = core.extension_grants(company, Some(ada)).await.unwrap();
    let skill = grants
        .iter()
        .find(|g| g.kind == ExtensionKind::Skill)
        .expect("a built-in skill can be granted")
        .tool
        .clone();

    // The employee alone cannot hold it while the company does not allow it.
    assert!(
        core.extension_grant_set(&owner, company, Some(ada), &skill, true)
            .await
            .is_err()
    );
    core.extension_grant_set(&owner, company, None, &skill, true)
        .await
        .unwrap();
    // The company allows it; the employee does not hold it yet.
    assert!(
        !core
            .org
            .effective_tools(ada)
            .await
            .unwrap()
            .contains(&skill)
    );
    core.extension_grant_set(&owner, company, Some(ada), &skill, true)
        .await
        .unwrap();
    assert!(
        core.org
            .effective_tools(ada)
            .await
            .unwrap()
            .contains(&skill)
    );
    let g = core.extension_grants(company, Some(ada)).await.unwrap();
    let row = g.iter().find(|g| g.tool == skill).unwrap();
    assert!(row.company_allows && row.employee_has == Some(true));

    // Not a person: refused.
    assert!(matches!(
        core.extension_grant_set(
            &aai_security::Actor::System,
            company,
            Some(ada),
            &skill,
            false
        )
        .await,
        Err(CoreError::PermissionDenied(_))
    ));
    // Unknown and non-extension grants are refused.
    assert!(
        core.extension_grant_set(&owner, company, None, "skill.nope/nothing", true)
            .await
            .is_err()
    );
    assert!(
        core.extension_grant_set(&owner, company, None, "shell", true)
            .await
            .is_err()
    );

    // Withdrawn from the company: the employee keeps the entry but gets nothing.
    core.extension_grant_set(&owner, company, None, &skill, false)
        .await
        .unwrap();
    assert!(
        !core
            .org
            .effective_tools(ada)
            .await
            .unwrap()
            .contains(&skill)
    );

    // A package switched off is audited and reported.
    let builtin = packages.iter().find(|p| p.package.first_party).unwrap();
    let off = core
        .skill_package_set_enabled(&owner, &builtin.package.id, false)
        .await
        .unwrap();
    assert!(!off.enabled);
}

#[tokio::test]
async fn an_installed_skill_waits_for_review_and_reaches_nobody_until_assigned() {
    use aai_app::extensions::skills::AssignScope;
    use aai_skills::{Permissions, Scope, VersionState};

    let (core, owner, dir) = world().await;
    let company = core
        .org
        .create_company(NewCompany::named("Studio"))
        .await
        .unwrap()
        .id;
    let ada = core
        .org
        .hire_employee(NewEmployee::new(
            company,
            "Ada",
            "Writer",
            RoleKind::Specialist,
        ))
        .await
        .unwrap()
        .id;
    let folder = dir.path().join("incoming").join("style-guide");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(
        folder.join("SKILL.md"),
        "---\nname: style-guide\ndescription: House style for client letters.\n---\n\nUse short sentences.\n",
    )
    .unwrap();
    let path = folder.to_string_lossy().to_string();

    // Not a person, a relative path and a missing path are refused.
    assert!(matches!(
        core.skill_stage(&aai_security::Actor::System, &path).await,
        Err(CoreError::PermissionDenied(_))
    ));
    assert!(core.skill_stage(&owner, "style-guide").await.is_err());

    let review = core.skill_stage(&owner, &path).await.unwrap();
    assert_eq!(review.version.state, VersionState::PendingReview);
    let id = review.package.id.clone();
    let version = review.version.version.clone();
    // Waiting for review: it has no installed version and cannot be assigned.
    assert!(
        core.skill_assign(&owner, &id, "style-guide", AssignScope::Global, true)
            .await
            .is_err()
    );
    // Approval is bound to the content that was reviewed.
    assert!(matches!(
        core.skill_approve(&owner, &id, &version, "0000", Permissions::none(), false)
            .await,
        Err(CoreError::Conflict(_))
    ));
    let pkg = core
        .skill_approve(
            &owner,
            &id,
            &version,
            &review.version.content_hash,
            Permissions::none(),
            review.serious_findings > 0,
        )
        .await
        .unwrap();
    assert_eq!(pkg.active_version.as_deref(), Some(version.as_str()));

    // Installed, but assigned to nobody.
    let view = core
        .skill_packages()
        .await
        .unwrap()
        .into_iter()
        .find(|p| p.package.id == id)
        .unwrap();
    assert!(view.assignments.is_empty());
    assert_eq!(view.skills.len(), 1);

    let assigned = core
        .skill_assign(&owner, &id, "style-guide", AssignScope::Employee(ada), true)
        .await
        .unwrap();
    assert_eq!(assigned.len(), 1);
    assert_eq!(assigned[0].scope, Scope::Employee(ada.to_string()));
    let left = core
        .skill_unassign(&owner, &id, "style-guide", AssignScope::Employee(ada))
        .await
        .unwrap();
    assert!(left.is_empty());
    // Assigning to an employee that does not exist is refused.
    assert!(
        core.skill_assign(
            &owner,
            &id,
            "style-guide",
            AssignScope::Employee(aai_core::id::EmployeeId::new()),
            true
        )
        .await
        .is_err()
    );

    // Its grant is offered to companies and employees.
    let grants = core.extension_grants(company, Some(ada)).await.unwrap();
    assert!(
        grants
            .iter()
            .any(|g| g.tool == format!("skill.{id}/style-guide"))
    );

    core.skill_uninstall(&owner, &id).await.unwrap();
    assert!(
        !core
            .skill_packages()
            .await
            .unwrap()
            .iter()
            .any(|p| p.package.id == id)
    );
    // Built-in packages cannot be uninstalled, and the refusal is audited.
    let builtin = aai_skills::BUILTIN_PACKAGE_ID;
    assert!(core.skill_uninstall(&owner, builtin).await.is_err());
    let failed = core
        .security
        .audit()
        .query(&aai_security::AuditQuery {
            action: Some("package.install".into()),
            outcome: Some(aai_security::AuditOutcome::Failed),
            ..Default::default()
        })
        .await
        .unwrap()
        .entries;
    assert_eq!(
        failed.len(),
        2,
        "wrong hash and built-in uninstall: {failed:?}"
    );
}

#[tokio::test]
async fn a_staged_package_can_be_rejected() {
    let (core, owner, dir) = world().await;
    let folder = dir.path().join("incoming").join("notes");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(
        folder.join("SKILL.md"),
        "---\nname: notes\ndescription: Meeting notes.\n---\n\nWrite notes.\n",
    )
    .unwrap();
    let review = core
        .skill_stage(&owner, &folder.to_string_lossy())
        .await
        .unwrap();
    core.skill_reject(&owner, &review.package.id, &review.version.version, "")
        .await
        .unwrap();
    let again = core
        .skill_review(&review.package.id, &review.version.version)
        .await
        .unwrap();
    assert_eq!(again.version.state, aai_skills::VersionState::Rejected);
}

#[tokio::test]
async fn a_tool_can_be_made_to_wait_for_the_owner() {
    let (core, owner, _dir) = world().await;
    let added = core
        .mcp_server_add(
            &owner,
            NewServerInput::Remote {
                name: "Issues".into(),
                url: "http://127.0.0.1:9/mcp".into(),
            },
        )
        .await
        .unwrap();
    // No tool has been read from the server: there is nothing to change.
    assert!(
        core.mcp_set_tool_approval(&owner, added.server.id, "create_issue", true)
            .await
            .is_err()
    );
    assert!(matches!(
        core.mcp_set_tool_approval(
            &aai_security::Actor::System,
            added.server.id,
            "create_issue",
            true
        )
        .await,
        Err(CoreError::PermissionDenied(_))
    ));
}

/// The permission to work through an agent app on this PC is given from the
/// same screens: the company first, then the employee, and taken back there.
#[tokio::test]
async fn agent_apps_are_allowed_like_any_other_grant() {
    let (core, owner, _dir) = world().await;
    let company = company(&core).await;
    let ada = core
        .org
        .hire_employee(NewEmployee::new(
            company,
            "Ada",
            "Writer",
            RoleKind::Specialist,
        ))
        .await
        .unwrap()
        .id;
    let apps = aai_extagent::PERM_EXTERNAL_AGENT;
    let row = async || {
        let grants = core.extension_grants(company, Some(ada)).await.unwrap();
        grants.into_iter().find(|g| g.tool == apps).unwrap()
    };
    let before = row().await;
    assert_eq!(before.kind, ExtensionKind::AgentApps);
    assert!(before.known && !before.company_allows);
    assert_eq!(before.employee_has, Some(false));

    // Not before the company allows it, and never by anyone but a person.
    let set = async |who: &aai_security::Actor, employee, on| {
        core.extension_grant_set(who, company, employee, apps, on)
            .await
    };
    assert!(set(&owner, Some(ada), true).await.is_err());
    assert!(set(&aai_security::Actor::System, None, true).await.is_err());
    set(&owner, None, true).await.unwrap();
    set(&owner, Some(ada), true).await.unwrap();
    let held = core.org.effective_tools(ada).await.unwrap();
    assert!(held.iter().any(|t| t == apps));

    set(&owner, Some(ada), false).await.unwrap();
    assert_eq!(row().await.employee_has, Some(false));
    let held = core.org.effective_tools(ada).await.unwrap();
    assert!(!held.iter().any(|t| t == apps));
}

/// Letting a company work through the owner's own account is the owner's
/// decision. An admin or a manager of that company is refused.
#[tokio::test]
async fn only_the_owner_lets_a_company_use_the_agent_apps() {
    use aai_security::{CompanyScope, NewCredential, NewUser, Role, Secret};
    let password = |name: &str| format!("{name}-long-Passw0rd");
    let dir = tempfile::tempdir().unwrap();
    let core = AppCore::open_in_memory_at(dir.path()).await.unwrap();
    let company = company(&core).await;
    let authority = core.security.take_session_authority().unwrap();
    let boot = authority
        .bootstrap_owner("Olga", Some(NewCredential::password(password("Olga"))))
        .await
        .unwrap();
    let sign_in = async |user, name: &str| {
        let secret = Secret::new(password(name));
        let (session, _) = authority.login(user, &secret).await.unwrap();
        session.actor()
    };
    let owner = sign_in(boot.owner.id, "Olga").await;
    let apps = aai_extagent::PERM_EXTERNAL_AGENT;
    let with_agent_apps = || {
        let mut policy = aai_org::CompanyPolicy::default();
        policy.allowed_tools.push(apps.to_string());
        aai_org::TemplateOptions {
            policy: Some(policy),
            ..Default::default()
        }
    };
    for (name, role, scope) in [
        ("Ann", Role::Admin, CompanyScope::All),
        ("Mona", Role::Manager, CompanyScope::only([company])),
    ] {
        let new = NewUser {
            display_name: name.into(),
            role,
            scope,
            credential: NewCredential::password(password(name)),
        };
        let user = core.security.create_user(&owner, new).await.unwrap();
        let actor = sign_in(user.id, name).await;
        let refused = core
            .extension_grant_set(&actor, company, None, apps, true)
            .await;
        assert!(refused.is_err(), "{name} must not allow it");
        let policy = core.org.get_company(company).await.unwrap().policy;
        assert!(!policy.allowed_tools.iter().any(|t| t == apps), "{name}");

        // Nor by making a new company that already allows it.
        let options = with_agent_apps();
        let before = core.org.list_companies().await.unwrap().len();
        let refused = core
            .admin_create_company_from_template(
                &actor,
                aai_org::templates::SOFTWARE_STUDIO,
                options,
            )
            .await;
        assert!(
            refused.is_err(),
            "{name} must not create one that allows it"
        );
        assert_eq!(core.org.list_companies().await.unwrap().len(), before);
    }

    core.extension_grant_set(&owner, company, None, apps, true)
        .await
        .unwrap();
    let policy = core.org.get_company(company).await.unwrap().policy;
    assert!(policy.allowed_tools.iter().any(|t| t == apps));

    // The same template and options are fine when the owner asks.
    core.admin_create_company_from_template(
        &owner,
        aai_org::templates::SOFTWARE_STUDIO,
        with_agent_apps(),
    )
    .await
    .unwrap();
}
