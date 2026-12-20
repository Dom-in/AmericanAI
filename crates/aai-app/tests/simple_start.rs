//! The simple start: which models the first employee is offered, what is
//! created, that nothing is created when the model is not ready, that a
//! second try makes no second company, and that no model is called.

use aai_app::AppCore;
use aai_app::simple_start::{SimpleStartRequest, StartCost};
use aai_core::id::AccountId;
use aai_gateway::{InfoSource, MockProvider, ModelInfo, NewAccount, Pricing, ProviderKind, Role};
use aai_org::RoleKind;
use aai_security::Actor;
use aai_staffing::{ModelKey, Tier};
use serde_json::json;
use std::sync::Arc;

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
        account_id: account,
        model_id: model.into(),
    }
}

#[tokio::test]
async fn nothing_connected_offers_nothing() {
    let core = AppCore::open_in_memory().await.unwrap();
    assert!(core.simple_start_models().await.unwrap().is_empty());
}

#[tokio::test]
async fn an_unrated_key_offers_its_newest_chat_model_and_never_calls_it_free() {
    let core = AppCore::open_in_memory().await.unwrap();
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
    let offered = core.simple_start_models().await.unwrap();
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
    let offered = core.simple_start_models().await.unwrap();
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

    let thread = core
        .conversation_thread(made.conversation_id)
        .await
        .unwrap();
    assert!(
        thread.messages.is_empty(),
        "the owner sends the first message"
    );
    assert_eq!(thread.conversation.account_id, Some(acc));
    assert_eq!(thread.conversation.model_id.as_deref(), Some("gpt"));
    let persona = thread.conversation.system_prompt.unwrap();
    assert!(persona.contains("Ola, Asystentka at Moja firma"));
    assert!(persona.contains("maile klientów"));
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
async fn hiring_into_an_existing_company_and_opening_a_chat_with_them() {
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

    let chat = core.simple_start_chat(made.employee_id).await.unwrap();
    assert_eq!(chat.account_id, Some(acc));
    assert_eq!(chat.title, "Ola");
    let thread = core.conversation_thread(chat.id).await.unwrap();
    assert!(thread.messages.iter().all(|m| m.role != Role::User));
    assert!(mock.requests().is_empty());
}
