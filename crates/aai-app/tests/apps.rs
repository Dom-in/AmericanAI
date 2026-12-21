//! Apps from the Marketplace: connecting keeps credentials out of the
//! configuration, gives employees nothing, and disconnecting deletes them.

use aai_app::AppCore;
use aai_app::extensions::apps::catalogue::Support;
use aai_app::extensions::apps::{AppScope, ConnectAppInput, SETTING_APP_CONNECTIONS};
use aai_core::CoreError;
use aai_mcp::{McpTransport, TrustLevel, WorkforceState};
use aai_org::{NewCompany, NewEmployee, RoleKind};
use std::collections::BTreeMap;

const SECRET: &str = "github_pat_DO_NOT_STORE_1234567890";

async fn world() -> (AppCore, aai_security::Actor, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let core = AppCore::open_in_memory_at(dir.path()).await.unwrap();
    let authority = core.security.take_session_authority().unwrap();
    authority.bootstrap_owner("Owner", None).await.unwrap();
    let (session, _) = authority.start_unlocked_session().await.unwrap();
    (core, session.actor(), dir)
}

async fn company(core: &AppCore) -> aai_core::id::CompanyId {
    core.org
        .create_company(NewCompany::named("Acme"))
        .await
        .unwrap()
        .id
}

fn github(scope: AppScope) -> ConnectAppInput {
    ConnectAppInput {
        app_id: "github".into(),
        scope,
        git_account: None,
        values: BTreeMap::from([("token".to_string(), SECRET.to_string())]),
    }
}

#[tokio::test]
async fn the_catalogue_lists_apps_and_nothing_is_connected_at_first() {
    let (core, _owner, _dir) = world().await;
    let overview = core.apps().await.unwrap();
    assert!(overview.apps.iter().all(|a| a.connection.is_none()));
    let slack = overview.apps.iter().find(|a| a.app.id == "slack").unwrap();
    assert_eq!(slack.support, Support::OauthNotSupported);
}

#[tokio::test]
async fn a_token_goes_to_the_credential_store_and_never_into_the_configuration() {
    let (core, owner, _dir) = world().await;
    let company_id = company(&core).await;
    let view = core
        .app_connect(&owner, github(AppScope::Company { company_id }))
        .await
        .unwrap();

    let server = core.mcp.get_server(view.server_id).await.unwrap();
    let stored = serde_json::to_string(&server).unwrap();
    assert!(!stored.contains(SECRET), "{stored}");
    let McpTransport::Http(http) = &server.transport else {
        panic!("GitHub is a remote server")
    };
    let aai_mcp::HttpAuth::Bearer { token } = &http.auth else {
        panic!("the token is a bearer reference")
    };
    assert!(token.as_str().starts_with("mcp.app.github."));
    assert_eq!(
        core.secrets.get(token.as_str()).unwrap().as_deref(),
        Some(SECRET)
    );

    let record: serde_json::Value = core
        .db
        .settings()
        .get(SETTING_APP_CONNECTIONS)
        .await
        .unwrap()
        .unwrap();
    assert!(!record.to_string().contains(SECRET));
    let overview = serde_json::to_string(&core.apps().await.unwrap()).unwrap();
    assert!(!overview.contains(SECRET));
    let audit = core
        .security
        .audit()
        .query(&aai_security::AuditQuery::default())
        .await
        .unwrap()
        .entries;
    assert!(!audit.is_empty());
    assert!(!format!("{audit:?}").contains(SECRET));
}

#[tokio::test]
async fn connecting_gives_employees_no_tools() {
    let (core, owner, _dir) = world().await;
    let company_id = company(&core).await;
    let employee = core
        .org
        .hire_employee(NewEmployee::new(
            company_id,
            "Ada",
            "Developer",
            RoleKind::Specialist,
        ))
        .await
        .unwrap();
    let view = core
        .app_connect(
            &owner,
            github(AppScope::Employee {
                company_id,
                employee_id: employee.id,
            }),
        )
        .await
        .unwrap();
    assert!(!view.open_to_employees);
    assert_eq!(view.workforce, Some(WorkforceState::NotApproved));
    let server = core.mcp.get_server(view.server_id).await.unwrap();
    assert_eq!(server.trust, TrustLevel::Untrusted);
    assert_eq!(server.scope.employees, vec![employee.id.to_string()]);
    let grants = core
        .extension_grants(company_id, Some(employee.id))
        .await
        .unwrap();
    let permission = view.permission.unwrap();
    let grant = grants.iter().find(|g| g.tool == permission).unwrap();
    assert!(!grant.company_allows);
    assert_eq!(grant.employee_has, Some(false));
}

#[tokio::test]
async fn disconnecting_removes_the_server_and_its_credentials() {
    let (core, owner, _dir) = world().await;
    let company_id = company(&core).await;
    let view = core
        .app_connect(&owner, github(AppScope::Company { company_id }))
        .await
        .unwrap();
    let server = core.mcp.get_server(view.server_id).await.unwrap();
    let refs = server.transport.secret_refs();
    assert_eq!(refs.len(), 1);

    core.app_disconnect(&owner, "github").await.unwrap();
    assert!(core.mcp.get_server(view.server_id).await.is_err());
    for r in refs {
        assert_eq!(core.secrets.get(r.as_str()).unwrap(), None);
    }
    let overview = core.apps().await.unwrap();
    assert!(overview.apps.iter().all(|a| a.connection.is_none()));
}

#[tokio::test]
async fn only_a_person_connects_and_bad_input_stores_nothing() {
    let (core, owner, _dir) = world().await;
    let company_id = company(&core).await;
    let system = aai_security::Actor::System;
    assert!(matches!(
        core.app_connect(&system, github(AppScope::Company { company_id }))
            .await,
        Err(CoreError::PermissionDenied(_))
    ));
    let mut empty = github(AppScope::Company { company_id });
    empty.values.clear();
    assert!(core.app_connect(&owner, empty).await.is_err());
    let oauth = ConnectAppInput {
        app_id: "slack".into(),
        scope: AppScope::Company { company_id },
        git_account: None,
        values: BTreeMap::new(),
    };
    assert!(core.app_connect(&owner, oauth).await.is_err());
    assert!(core.mcp.list_servers().await.unwrap().is_empty());

    core.app_connect(&owner, github(AppScope::Company { company_id }))
        .await
        .unwrap();
    assert!(matches!(
        core.app_connect(&owner, github(AppScope::Company { company_id }))
            .await,
        Err(CoreError::Conflict(_))
    ));
}

#[tokio::test]
async fn a_local_app_waits_for_its_command_to_be_approved() {
    let (core, owner, _dir) = world().await;
    let company_id = company(&core).await;
    let view = core
        .app_connect(
            &owner,
            ConnectAppInput {
                app_id: "notion".into(),
                scope: AppScope::Company { company_id },
                git_account: None,
                values: BTreeMap::from([("token".to_string(), "ntn_secret_value".to_string())]),
            },
        )
        .await
        .unwrap();
    let launch = view.launch.unwrap();
    assert!(launch.required && !launch.approved);
    assert!(
        launch
            .command
            .unwrap()
            .contains("@notionhq/notion-mcp-server@")
    );
    assert!(matches!(
        core.app_test(&owner, "notion").await,
        Err(CoreError::ApprovalRequired(_))
    ));
}
