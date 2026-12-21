//! The simple start: which models the first employee is offered, what is
//! created, that nothing is created when the model is not ready, that a
//! second try makes no second company, and that no model is called.

use aai_app::AppCore;
use aai_app::simple_start::{SimpleStartRequest, StartAi, StartCost};
use aai_comms::{Page, Participant};
use aai_core::CoreError;
use aai_core::id::{AccountId, CompanyId, EmployeeId};
use aai_extagent::{PERM_EXTERNAL_AGENT, presets};
use aai_gateway::{
    InfoSource, MockProvider, MockStep, ModelInfo, NewAccount, Pricing, ProviderKind,
};
use aai_org::RoleKind;
use aai_security::{
    Actor, CompanyScope, NewCredential, NewUser, Role as UserRole, Secret, SessionAuthority,
};
use aai_staffing::{ModelKey, Tier};
use serde_json::json;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

async fn owner(core: &AppCore) -> Actor {
    let authority = core.security.take_session_authority().unwrap();
    authority.bootstrap_owner("Owner", None).await.unwrap();
    authority.start_unlocked_session().await.unwrap().0.actor()
}

/// An account of `kind` answered by a scripted provider listing `models`.
async fn account(
    core: &AppCore,
    kind: ProviderKind,
    models: Vec<ModelInfo>,
) -> (AccountId, MockProvider) {
    let a = core
        .gateway
        .add_account(NewAccount {
            provider: kind,
            display_name: format!("{kind:?}"),
            base_url: None,
            api_key: (kind != ProviderKind::Mock).then(|| "test-key".into()),
            account_group: None,
            priority: None,
            monthly_limit_usd: None,
        })
        .await
        .unwrap();
    let mock = MockProvider::with_models(models);
    core.gateway.install_provider(a.id, Arc::new(mock.clone()));
    core.gateway.discover_models(a.id).await.unwrap();
    (a.id, mock)
}

fn listed(id: &str, created: i64) -> ModelInfo {
    let mut m = ModelInfo::basic(id);
    m.details = json!({ "created": created });
    m
}

fn request(account: AccountId, model: &str) -> SimpleStartRequest {
    SimpleStartRequest {
        company_id: None,
        company_name: "Moja firma".into(),
        employee_name: "Ola".into(),
        employee_title: "Asystentka".into(),
        goal: "Odpisywanie na maile klientów".into(),
        ai: StartAi::Model {
            account_id: account,
            model_id: model.into(),
        },
    }
}

#[tokio::test]
async fn nothing_connected_offers_nothing() {
    let core = AppCore::open_in_memory().await.unwrap();
    let owner = owner(&core).await;
    assert!(core.simple_start_models(&owner).await.unwrap().is_empty());
}

#[tokio::test]
async fn an_unrated_key_offers_its_newest_chat_model_and_never_calls_it_free() {
    let core = AppCore::open_in_memory().await.unwrap();
    let owner = owner(&core).await;
    account(
        &core,
        ProviderKind::OpenAi,
        vec![
            listed("babbage-002", 900),
            listed("gpt-old", 100),
            listed("gpt-new", 300),
            listed("text-embedding-3-large", 800),
            listed("whisper-1", 700),
        ],
    )
    .await;
    let offered = core.simple_start_models(&owner).await.unwrap();
    let ids: Vec<&str> = offered.iter().map(|m| m.model_id.as_str()).collect();
    assert_eq!(ids, ["gpt-new", "gpt-old"]);
    assert!(offered.iter().all(|m| m.cost == StartCost::Metered));
}

#[tokio::test]
async fn the_owners_rating_wins_and_the_test_provider_is_last() {
    let core = AppCore::open_in_memory().await.unwrap();
    let owner = owner(&core).await;
    account(&core, ProviderKind::Mock, vec![ModelInfo::basic("demo")]).await;
    let mut local = ModelInfo::basic("llama");
    local.pricing = Some(Pricing {
        input_per_mtok: 0.0,
        output_per_mtok: 0.0,
        source: InfoSource::Local,
    });
    account(&core, ProviderKind::Ollama, vec![local]).await;
    account(
        &core,
        ProviderKind::OpenAi,
        vec![listed("gpt-a", 1), listed("gpt-b", 2)],
    )
    .await;
    core.staffing
        .set_tier(
            &owner,
            &ModelKey::new("open_ai", "gpt-a"),
            Tier::Strong,
            "good",
        )
        .await
        .unwrap();
    let offered = core.simple_start_models(&owner).await.unwrap();
    assert_eq!(offered.first().unwrap().model_id, "gpt-a");
    assert_eq!(offered.last().unwrap().cost, StartCost::TestOnly);
    let llama = offered.iter().find(|m| m.model_id == "llama").unwrap();
    assert_eq!(llama.cost, StartCost::Local);
}

#[tokio::test]
async fn beginning_creates_one_specialist_without_tools_and_calls_no_model() {
    let core = AppCore::open_in_memory().await.unwrap();
    let owner = owner(&core).await;
    let (acc, mock) = account(&core, ProviderKind::OpenAi, vec![listed("gpt", 1)]).await;

    let made = core
        .simple_start_begin(&owner, &request(acc, "gpt"))
        .await
        .unwrap();

    let company = core.org.get_company(made.company_id).await.unwrap();
    assert_eq!(company.name, "Moja firma");
    assert_eq!(
        company.policy,
        aai_org::CompanyPolicy::default(),
        "approvals stay as they ship"
    );
    let e = core.org.get_employee(made.employee_id).await.unwrap();
    assert_eq!(e.role_kind, RoleKind::Specialist);
    assert!(e.profile.tool_permissions.is_empty());
    assert!(core.staffing.chain(e.id).await.unwrap().is_some());

    assert!(mock.requests().is_empty(), "no model was called");
}

#[tokio::test]
async fn trying_again_makes_no_second_company_or_employee() {
    let core = AppCore::open_in_memory().await.unwrap();
    let owner = owner(&core).await;
    let (acc, _) = account(&core, ProviderKind::OpenAi, vec![listed("gpt", 1)]).await;
    let first = core
        .simple_start_begin(&owner, &request(acc, "gpt"))
        .await
        .unwrap();
    let second = core
        .simple_start_begin(&owner, &request(acc, "gpt"))
        .await
        .unwrap();
    assert_eq!(first.company_id, second.company_id);
    assert_eq!(first.employee_id, second.employee_id);
    assert_eq!(core.org.list_companies().await.unwrap().len(), 1);
}

#[tokio::test]
async fn a_model_that_is_not_ready_or_a_blank_name_creates_nothing() {
    let core = AppCore::open_in_memory().await.unwrap();
    let owner = owner(&core).await;
    let (acc, _) = account(&core, ProviderKind::OpenAi, vec![listed("gpt", 1)]).await;
    assert!(
        core.simple_start_begin(&owner, &request(acc, "gone"))
            .await
            .is_err()
    );
    let mut blank = request(acc, "gpt");
    blank.company_name = "  ".into();
    assert!(core.simple_start_begin(&owner, &blank).await.is_err());
    assert!(core.org.list_companies().await.unwrap().is_empty());
}

#[tokio::test]
async fn only_a_signed_in_person_can_begin() {
    let core = AppCore::open_in_memory().await.unwrap();
    let (acc, _) = account(&core, ProviderKind::OpenAi, vec![listed("gpt", 1)]).await;
    assert!(
        core.simple_start_begin(&Actor::System, &request(acc, "gpt"))
            .await
            .is_err()
    );
    assert!(core.org.list_companies().await.unwrap().is_empty());
}

#[tokio::test]
async fn hiring_into_an_existing_company_makes_no_other() {
    let core = AppCore::open_in_memory().await.unwrap();
    let owner = owner(&core).await;
    let (acc, mock) = account(&core, ProviderKind::OpenAi, vec![listed("gpt", 1)]).await;
    let company = core
        .org
        .create_company(aai_org::NewCompany::named("Acme"))
        .await
        .unwrap();
    let req = SimpleStartRequest {
        company_id: Some(company.id),
        ..request(acc, "gpt")
    };
    let made = core.simple_start_begin(&owner, &req).await.unwrap();
    assert_eq!(made.company_id, company.id);
    assert_eq!(core.org.list_companies().await.unwrap().len(), 1);

    assert!(mock.requests().is_empty());
}

fn password(name: &str) -> String {
    format!("{name}-long-Passw0rd")
}

/// A signed-in person with `role` who may see `company` only, named after both.
async fn person(
    core: &AppCore,
    authority: &SessionAuthority,
    owner: &Actor,
    role: UserRole,
    company: CompanyId,
) -> Actor {
    let name = format!("{role:?}-{company}");
    let new = NewUser {
        display_name: name.clone(),
        role,
        scope: CompanyScope::only([company]),
        credential: NewCredential::password(password(&name)),
    };
    let user = core.security.create_user(owner, new).await.unwrap();
    let secret = Secret::new(password(&name));
    authority.login(user.id, &secret).await.unwrap().0.actor()
}

/// Reusing a company or an employee that is already there creates neither,
/// so it must be checked like hiring one.
#[tokio::test]
async fn an_existing_company_is_reused_only_by_someone_who_may_hire_there() {
    let core = AppCore::open_in_memory().await.unwrap();
    let authority = core.security.take_session_authority().unwrap();
    let boot = authority
        .bootstrap_owner("Owner", Some(NewCredential::password(password("Owner"))))
        .await
        .unwrap();
    let secret = Secret::new(password("Owner"));
    let owner = authority
        .login(boot.owner.id, &secret)
        .await
        .unwrap()
        .0
        .actor();
    let (acc, _) = account(&core, ProviderKind::OpenAi, vec![listed("gpt", 1)]).await;
    let made = core
        .simple_start_begin(&owner, &request(acc, "gpt"))
        .await
        .unwrap();
    let other = core
        .org
        .create_company(aai_org::NewCompany::named("Other"))
        .await
        .unwrap()
        .id;
    let by_id = SimpleStartRequest {
        company_id: Some(made.company_id),
        ..request(acc, "gpt")
    };
    let denied = |e: CoreError| assert!(matches!(e, CoreError::PermissionDenied(_)), "{e:?}");

    let viewer = person(&core, &authority, &owner, UserRole::Viewer, made.company_id).await;
    let outsider = person(&core, &authority, &owner, UserRole::Manager, other).await;
    for who in [&viewer, &outsider] {
        for req in [&by_id, &request(acc, "gpt")] {
            denied(core.simple_start_begin(who, req).await.unwrap_err());
        }
    }
    denied(core.simple_start_models(&viewer).await.unwrap_err());
    assert_eq!(
        core.org
            .list_employees(made.company_id, true)
            .await
            .unwrap()
            .len(),
        1
    );

    let manager = person(
        &core,
        &authority,
        &owner,
        UserRole::Manager,
        made.company_id,
    )
    .await;
    let again = core.simple_start_begin(&manager, &by_id).await.unwrap();
    assert_eq!(again.employee_id, made.employee_id);
}

/// A signed-in stand-in for Claude Code, and a request to work through it.
async fn claude(core: &AppCore, owner: &Actor, dir: &Path) -> SimpleStartRequest {
    let exe = dir.join(format!("claude{}", std::env::consts::EXE_SUFFIX));
    std::fs::copy(env!("CARGO_BIN_EXE_aai-app-fake-cli"), &exe).unwrap();
    std::fs::write(dir.join("signed-in"), "yes").unwrap();
    let mut spec = presets::claude_code_subscription();
    spec.executable = exe.to_string_lossy().into_owned();
    core.ext_agent_save(owner, spec).await.unwrap();
    SimpleStartRequest {
        ai: StartAi::Agent {
            agent_id: "claude-code".into(),
        },
        ..request(AccountId::new(), "")
    }
}

#[tokio::test]
async fn the_owners_claude_account_answers_in_the_chat_after_one_start() {
    let dir = tempfile::tempdir().unwrap();
    let core = AppCore::open_in_memory_at(&dir.path().join("ws"))
        .await
        .unwrap();
    let owner = owner(&core).await;
    let req = claude(&core, &owner, dir.path()).await;

    let made = core.simple_start_begin(&owner, &req).await.unwrap();
    let again = core.simple_start_begin(&owner, &req).await.unwrap();
    assert_eq!(made, again, "a second try makes no second employee");
    let e = core.org.get_employee(made.employee_id).await.unwrap();
    assert_eq!(e.profile.tool_permissions, [PERM_EXTERNAL_AGENT]);
    let page = || core.team_chat_page(&owner, made.employee_id, Page::default());
    let before = page().await.unwrap();
    assert!(
        before.messages.is_empty() && before.replies.is_empty(),
        "nothing is sent before the owner's message"
    );

    answered(&core, &owner, made.employee_id).await;
}

/// The owner writes, and the employee's answer arrives in the same chat.
async fn answered(core: &AppCore, owner: &Actor, employee: EmployeeId) {
    core.team_chat_post(owner, employee, "Hello").await.unwrap();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(60);
    loop {
        let p = core
            .team_chat_page(owner, employee, Page::default())
            .await
            .unwrap();
        if p.messages.len() == 2 {
            assert_eq!(p.messages[1].author, Participant::Employee(employee));
            return;
        }
        assert!(tokio::time::Instant::now() < deadline, "no answer: {p:#?}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

#[tokio::test]
async fn an_employee_on_a_connected_model_answers_in_the_chat() {
    let dir = tempfile::tempdir().unwrap();
    let core = AppCore::open_in_memory_at(dir.path()).await.unwrap();
    let owner = owner(&core).await;
    let (acc, mock) = account(&core, ProviderKind::OpenAi, vec![listed("gpt", 1)]).await;
    let made = core
        .simple_start_begin(&owner, &request(acc, "gpt"))
        .await
        .unwrap();
    assert!(mock.requests().is_empty());
    mock.push(MockStep::Text("Good morning.".into()));
    answered(&core, &owner, made.employee_id).await;
}

#[tokio::test]
async fn an_app_that_is_signed_out_on_an_api_key_or_unable_to_chat_creates_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let core = AppCore::open_in_memory_at(&dir.path().join("ws"))
        .await
        .unwrap();
    let owner = owner(&core).await;
    let req = claude(&core, &owner, dir.path()).await;
    let refused = async |req: &SimpleStartRequest| {
        let e = core.simple_start_begin(&owner, req).await.unwrap_err();
        assert!(matches!(e, CoreError::Invalid(_)), "{e:?}");
    };
    std::fs::write(dir.path().join("mode"), "api-key").unwrap();
    refused(&req).await;
    std::fs::remove_file(dir.path().join("mode")).unwrap();
    std::fs::remove_file(dir.path().join("signed-in")).unwrap();
    refused(&req).await;
    let other = SimpleStartRequest {
        ai: StartAi::Agent {
            agent_id: "antigravity".into(),
        },
        ..req
    };
    refused(&other).await;
    assert!(core.org.list_companies().await.unwrap().is_empty());
}

fn later() -> SimpleStartRequest {
    SimpleStartRequest {
        ai: StartAi::Later,
        ..request(AccountId::new(), "")
    }
}

#[tokio::test]
async fn without_an_ai_the_company_and_employee_are_made_and_their_work_waits() {
    let dir = tempfile::tempdir().unwrap();
    let core = AppCore::open_in_memory_at(dir.path()).await.unwrap();
    let owner = owner(&core).await;

    let made = core.simple_start_begin(&owner, &later()).await.unwrap();
    let again = core.simple_start_begin(&owner, &later()).await.unwrap();
    assert_eq!(made, again, "a second try makes no second employee");
    let company = core.org.get_company(made.company_id).await.unwrap();
    assert_eq!(company.mission, "Odpisywanie na maile klientów");
    let e = core.org.get_employee(made.employee_id).await.unwrap();
    assert!(e.profile.tool_permissions.is_empty());
    assert!(core.staffing.chain(e.id).await.unwrap().is_none());

    core.team_chat_post(&owner, made.employee_id, "Hello")
        .await
        .unwrap();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(60);
    loop {
        let p = core
            .team_chat_page(&owner, made.employee_id, Page::default())
            .await
            .unwrap();
        assert_eq!(p.messages.len(), 1, "nothing answers: {p:#?}");
        if p.replies.iter().any(|r| r.waits_for.is_some()) {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "not waiting: {p:#?}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

#[tokio::test]
async fn an_ai_connected_later_answers_and_is_not_replaced_after() {
    let dir = tempfile::tempdir().unwrap();
    let core = AppCore::open_in_memory_at(dir.path()).await.unwrap();
    let owner = owner(&core).await;
    let made = core.simple_start_begin(&owner, &later()).await.unwrap();
    let (acc, mock) = account(&core, ProviderKind::OpenAi, vec![listed("gpt", 1)]).await;
    let gpt = StartAi::Model {
        account_id: acc,
        model_id: "gpt".into(),
    };

    assert!(
        core.simple_start_connect(&Actor::System, made.employee_id, &gpt)
            .await
            .is_err()
    );
    assert!(
        core.simple_start_connect(&owner, made.employee_id, &StartAi::Later)
            .await
            .is_err()
    );
    core.simple_start_connect(&owner, made.employee_id, &gpt)
        .await
        .unwrap();
    assert!(
        core.staffing
            .chain(made.employee_id)
            .await
            .unwrap()
            .is_some()
    );
    let twice = core
        .simple_start_connect(&owner, made.employee_id, &gpt)
        .await
        .unwrap_err();
    assert!(matches!(twice, CoreError::Invalid(_)), "{twice:?}");
    assert!(mock.requests().is_empty(), "connecting calls no model");

    mock.push(MockStep::Text("Good morning.".into()));
    answered(&core, &owner, made.employee_id).await;
}

#[tokio::test]
async fn a_real_ai_connected_after_practice_mode_replaces_it_and_answers() {
    let dir = tempfile::tempdir().unwrap();
    let core = AppCore::open_in_memory_at(dir.path()).await.unwrap();
    let owner = owner(&core).await;
    let (practice, _) = account(&core, ProviderKind::Mock, vec![listed("mock-fast", 1)]).await;
    let made = core
        .simple_start_begin(&owner, &request(practice, "mock-fast"))
        .await
        .unwrap();
    let before = core
        .staffing
        .chain(made.employee_id)
        .await
        .unwrap()
        .unwrap();
    let (acc, mock) = account(&core, ProviderKind::OpenAi, vec![listed("gpt", 1)]).await;
    let gpt = StartAi::Model {
        account_id: acc,
        model_id: "gpt".into(),
    };

    core.simple_start_connect(&owner, made.employee_id, &gpt)
        .await
        .unwrap();
    let after = core
        .staffing
        .chain(made.employee_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        after.version,
        before.version + 1,
        "a new version, so it can be undone"
    );
    let first = after.chain.steps.iter().find_map(|s| s.as_try()).unwrap();
    assert_eq!(first.target.account_id(), Some(acc));
    assert!(mock.requests().is_empty(), "connecting calls no model");

    let real = core
        .simple_start_connect(&owner, made.employee_id, &gpt)
        .await
        .unwrap_err();
    assert!(
        matches!(real, CoreError::Invalid(_)),
        "a real AI is never replaced: {real:?}"
    );

    mock.push(MockStep::Text("Good morning.".into()));
    answered(&core, &owner, made.employee_id).await;
}

#[tokio::test]
async fn the_owners_claude_account_connected_later_answers_in_the_chat() {
    let dir = tempfile::tempdir().unwrap();
    let core = AppCore::open_in_memory_at(&dir.path().join("ws"))
        .await
        .unwrap();
    let owner = owner(&core).await;
    let made = core.simple_start_begin(&owner, &later()).await.unwrap();
    let req = claude(&core, &owner, dir.path()).await;

    core.simple_start_connect(&owner, made.employee_id, &req.ai)
        .await
        .unwrap();
    let e = core.org.get_employee(made.employee_id).await.unwrap();
    assert_eq!(e.profile.tool_permissions, [PERM_EXTERNAL_AGENT]);
    let company = core.org.get_company(made.company_id).await.unwrap();
    assert!(company.policy.allows_tool(PERM_EXTERNAL_AGENT));

    answered(&core, &owner, made.employee_id).await;
}

/// The vendor app answers on the owner's own account and plan: nobody else
/// may start or connect an employee on it, from any path (S123).
#[tokio::test]
async fn only_the_owner_starts_an_employee_on_their_own_claude_account() {
    let dir = tempfile::tempdir().unwrap();
    let core = AppCore::open_in_memory_at(&dir.path().join("ws"))
        .await
        .unwrap();
    let authority = core.security.take_session_authority().unwrap();
    let boot = authority
        .bootstrap_owner("Owner", Some(NewCredential::password(password("Owner"))))
        .await
        .unwrap();
    let owner = authority
        .login(boot.owner.id, &Secret::new(password("Owner")))
        .await
        .unwrap()
        .0
        .actor();
    let made = core.simple_start_begin(&owner, &later()).await.unwrap();
    let req = claude(&core, &owner, dir.path()).await;
    let by_id = SimpleStartRequest {
        company_id: Some(made.company_id),
        ..req.clone()
    };
    for role in [UserRole::Admin, UserRole::Manager, UserRole::Member] {
        let name = format!("{role:?}");
        let new = NewUser {
            display_name: name.clone(),
            role,
            // An admin is for every company.
            scope: if role == UserRole::Admin {
                CompanyScope::All
            } else {
                CompanyScope::only([made.company_id])
            },
            credential: NewCredential::password(password(&name)),
        };
        let user = core.security.create_user(&owner, new).await.unwrap();
        let secret = Secret::new(password(&name));
        let p = authority.login(user.id, &secret).await.unwrap().0.actor();
        for r in [
            core.simple_start_connect(&p, made.employee_id, &req.ai)
                .await
                .map(|_| ()),
            core.simple_start_begin(&p, &by_id).await.map(|_| ()),
        ] {
            match r {
                Err(CoreError::PermissionDenied(why)) => {
                    assert_eq!(why, aai_app::ext_agents::OWNERS_OWN_ACCOUNT, "{role:?}")
                }
                other => panic!("{role:?} was not refused: {other:?}"),
            }
        }
    }
    // Nothing was half set up for them.
    let e = core.org.get_employee(made.employee_id).await.unwrap();
    assert!(e.profile.tool_permissions.is_empty());
    assert_eq!(
        core.ext_agent_staffing(made.employee_id).await.unwrap(),
        None
    );
    assert_eq!(
        core.org
            .list_employees(made.company_id, true)
            .await
            .unwrap()
            .len(),
        1
    );

    core.simple_start_connect(&owner, made.employee_id, &req.ai)
        .await
        .unwrap();
    assert_eq!(
        core.ext_agent_staffing(made.employee_id)
            .await
            .unwrap()
            .as_deref(),
        Some("claude-code")
    );
}

/// A ChatGPT plan is the owner's own sign-in too: nobody else may start an
/// employee on it or let employees use it while the owner is away (S137).
#[tokio::test]
async fn only_the_owner_starts_an_employee_on_their_own_chatgpt_plan() {
    let core = AppCore::open_in_memory().await.unwrap();
    let authority = core.security.take_session_authority().unwrap();
    let boot = authority
        .bootstrap_owner("Owner", Some(NewCredential::password(password("Owner"))))
        .await
        .unwrap();
    let owner = authority
        .login(boot.owner.id, &Secret::new(password("Owner")))
        .await
        .unwrap()
        .0
        .actor();
    let made = core.simple_start_begin(&owner, &later()).await.unwrap();
    let (acc, _) = account(&core, ProviderKind::OpenAi, vec![listed("gpt", 1)]).await;
    // As a sign-in would leave it.
    let kind = serde_json::to_value(ProviderKind::ChatGptPlan).unwrap();
    aai_storage::sqlx::query("UPDATE provider_accounts SET provider = ?1 WHERE id = ?2")
        .bind(kind.as_str().unwrap())
        .bind(acc.to_string())
        .execute(core.db.pool())
        .await
        .unwrap();
    let plan = StartAi::Model {
        account_id: acc,
        model_id: "gpt".into(),
    };
    let by_id = SimpleStartRequest {
        company_id: Some(made.company_id),
        ..request(acc, "gpt")
    };
    let owners = |r: Result<(), CoreError>, who: &str| match r {
        Err(CoreError::PermissionDenied(why)) => {
            assert_eq!(why, aai_app::ext_agents::OWNERS_OWN_PLAN, "{who}")
        }
        other => panic!("{who} was not refused: {other:?}"),
    };
    for role in [UserRole::Admin, UserRole::Manager, UserRole::Member] {
        let name = format!("{role:?}");
        let new = NewUser {
            display_name: name.clone(),
            role,
            scope: if role == UserRole::Admin {
                CompanyScope::All
            } else {
                CompanyScope::only([made.company_id])
            },
            credential: NewCredential::password(password(&name)),
        };
        let user = core.security.create_user(&owner, new).await.unwrap();
        let secret = Secret::new(password(&name));
        let p = authority.login(user.id, &secret).await.unwrap().0.actor();
        owners(
            core.simple_start_connect(&p, made.employee_id, &plan).await,
            &name,
        );
        owners(core.simple_start_begin(&p, &by_id).await.map(|_| ()), &name);
        owners(
            core.admin_chatgpt_background_use(&p, acc, true).await,
            &name,
        );
    }
    assert!(
        core.staffing
            .chain(made.employee_id)
            .await
            .unwrap()
            .is_none()
    );
}
