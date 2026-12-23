//! "Check it now" in the hire step: one request on a person's click decides
//! whether a model whose provider says nothing about tools can be hired on.

use aai_app::jobs::{
    AiSkip, CheckCost, HireModelOption, HireModelRef, HireOutcome, ProfileHire, ToolCheckRequest,
    ToolCheckRun,
};
use aai_app::{AppCore, NewConversation, TurnRequest};
use aai_budget::{Limit, Period, Scope};
use aai_core::CoreError;
use aai_core::id::{CompanyId, EmployeeId};
use aai_gateway::{
    AccountPatch, Capabilities, ChatRequest, ChatResponse, ContentPart, EventStream,
    MemorySecretStore, Message, MockProvider, MockStep, ModelInfo, ModelProvider, NewAccount,
    ProviderError, ProviderKind, ProviderResult, Role, StopReason, Support, Usage,
};
use aai_jobs::RESEARCHER;
use aai_org::NewCompany;
use aai_security::{
    Actor, AuditQuery, AuditRecord, CompanyScope, NewCredential, NewUser, Role as UserRole, Secret,
    SessionAuthority,
};
use serde_json::json;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// The mock, which calls the tool it is given when `calls_tools` is on.
#[derive(Clone)]
struct Model {
    mock: MockProvider,
    calls_tools: Arc<AtomicBool>,
}

#[async_trait::async_trait]
impl ModelProvider for Model {
    async fn list_models(&self) -> ProviderResult<Vec<ModelInfo>> {
        self.mock.list_models().await
    }
    async fn chat(&self, req: &ChatRequest) -> ProviderResult<ChatResponse> {
        if self.calls_tools.load(Ordering::SeqCst) {
            let asked = req.messages[0].text();
            let word = asked.split('"').nth(1).unwrap().to_string();
            self.mock.push(MockStep::Respond(ChatResponse {
                model: req.model.clone(),
                message: Message {
                    role: Role::Assistant,
                    content: vec![ContentPart::ToolCall {
                        id: "1".into(),
                        name: req.tools[0].name.clone(),
                        arguments: json!({ "name": word }),
                    }],
                },
                stop_reason: StopReason::ToolUse,
                usage: Usage::default(),
            }));
        }
        self.mock.chat(req).await
    }
    async fn chat_stream(&self, req: &ChatRequest) -> ProviderResult<EventStream> {
        self.mock.chat_stream(req).await
    }
}

struct World {
    core: AppCore,
    model: Model,
    authority: SessionAuthority,
    owner: Actor,
    company: CompanyId,
    chosen: HireModelRef,
    _dir: tempfile::TempDir,
}

fn password(name: &str) -> String {
    format!("{name}-long-Passw0rd")
}

/// One connected model, rated by nobody, whose provider says `tools`.
async fn world_where(tools: Support) -> World {
    let dir = tempfile::tempdir().unwrap();
    let core = AppCore::open_with_secrets(dir.path(), Arc::new(MemorySecretStore::default()))
        .await
        .unwrap();
    let mut info = ModelInfo::basic("m");
    info.context_window = Some(128_000);
    info.capabilities = Capabilities {
        tools,
        ..Default::default()
    };
    let model = Model {
        mock: MockProvider::with_models(vec![info]),
        calls_tools: Arc::new(AtomicBool::new(false)),
    };
    let account = core
        .gateway
        .add_account(NewAccount {
            provider: ProviderKind::Mock,
            display_name: "Main".into(),
            base_url: None,
            api_key: None,
            account_group: None,
            priority: None,
            monthly_limit_usd: None,
        })
        .await
        .unwrap();
    core.gateway
        .install_provider(account.id, Arc::new(model.clone()));
    core.gateway.discover_models(account.id).await.unwrap();
    let authority = core.security.take_session_authority().unwrap();
    let boot = authority
        .bootstrap_owner("Olga", Some(NewCredential::password(password("Olga"))))
        .await
        .unwrap();
    let owner = authority
        .login(boot.owner.id, &Secret::new(password("Olga")))
        .await
        .unwrap()
        .0
        .actor();
    let company = core
        .org
        .create_company(NewCompany::named("Acme"))
        .await
        .unwrap()
        .id;
    World {
        chosen: HireModelRef {
            provider: "mock".into(),
            model_id: "m".into(),
            account_id: account.id,
        },
        core,
        model,
        authority,
        owner,
        company,
        _dir: dir,
    }
}

impl World {
    fn request(&self) -> ToolCheckRequest {
        ToolCheckRequest {
            company_id: self.company,
            model: self.chosen.clone(),
        }
    }
    async fn check(&self) -> ToolCheckRun {
        self.core
            .check_model_tools(&self.owner, &self.request())
            .await
            .unwrap()
    }
    async fn option(&self) -> HireModelOption {
        let mut all = self
            .core
            .job_hire_models(RESEARCHER, self.company)
            .await
            .unwrap();
        assert_eq!(all.len(), 1);
        all.remove(0)
    }
    async fn hire(&self) -> Result<HireOutcome, CoreError> {
        let hire = ProfileHire {
            profile_id: RESEARCHER.into(),
            profile_version: self.core.jobs.get(RESEARCHER).await.unwrap().version,
            company_id: self.company,
            department_id: None,
            manager_id: None,
            name: None,
            model: self.chosen.clone(),
            stated_purpose: None,
            accept_unrated: true,
            accept_warnings: false,
        };
        self.core.job_hire_confirm(&self.owner, &hire).await
    }
    async fn audited(&self) -> Vec<AuditRecord> {
        let q = AuditQuery {
            action: Some("model.tool_check".into()),
            ..Default::default()
        };
        self.core.security.audit().query(&q).await.unwrap().entries
    }
    fn sent(&self) -> usize {
        self.model.mock.requests().len()
    }
    /// A signed-in admin of every company.
    async fn admin(&self) -> Actor {
        let new = NewUser {
            display_name: "Max".into(),
            role: UserRole::Admin,
            scope: CompanyScope::All,
            credential: NewCredential::password(password("Max")),
        };
        let user = self
            .core
            .security
            .create_user(&self.owner, new)
            .await
            .unwrap();
        let login = self
            .authority
            .login(user.id, &Secret::new(password("Max")))
            .await;
        login.unwrap().0.actor()
    }
    /// The account becomes a personal plan, as a sign-in would make it.
    async fn make_it_a_plan(&self) {
        let kind = serde_json::to_value(ProviderKind::ChatGptPlan).unwrap();
        aai_storage::sqlx::query("UPDATE provider_accounts SET provider = ?1 WHERE id = ?2")
            .bind(kind.as_str().unwrap())
            .bind(self.chosen.account_id.to_string())
            .execute(self.core.db.pool())
            .await
            .unwrap();
    }
    async fn stored_checks(&self) -> (usize, i64) {
        let checks = self.core.catalog.tool_checks().await.unwrap().len();
        let probes: i64 = aai_storage::sqlx::query_scalar("SELECT COUNT(*) FROM model_probes")
            .fetch_one(self.core.db.pool())
            .await
            .unwrap();
        (checks, probes)
    }
}

#[tokio::test]
async fn a_correct_call_is_recorded_and_the_hire_goes_on() {
    let w = world_where(Support::Unknown).await;
    let before = w.option().await;
    assert!(before.can_check_tools && !before.eligible && !before.unrated_choice);
    assert!(before.tools_tested.is_none());
    assert!(w.hire().await.is_err(), "not without the check");
    assert_eq!(w.sent(), 0, "looking and hiring never ask the model");

    w.model.calls_tools.store(true, Ordering::SeqCst);
    let ToolCheckRun::Checked { tested } = w.check().await else {
        panic!("expected a result");
    };
    assert!(tested.passed);
    assert_eq!(w.sent(), 1, "one request");

    let after = w.option().await;
    assert_eq!(after.tools_tested, Some(tested));
    assert!(after.unrated_choice && !after.can_check_tools);
    // What the provider reports is left as it was.
    let listed = w.core.gateway.models(None).await.unwrap();
    assert_eq!(listed[0].info.capabilities.tools, Support::Unknown);
    let audit = w.audited().await;
    assert_eq!(audit.len(), 1);
    assert_eq!(audit[0].details["result"]["tested"]["passed"], true);

    // Already known: no second request.
    assert!(matches!(
        w.core.check_model_tools(&w.owner, &w.request()).await,
        Err(CoreError::Invalid(_))
    ));
    assert_eq!(w.sent(), 1);
    assert!(matches!(w.hire().await.unwrap(), HireOutcome::Hired { .. }));
}

#[tokio::test]
async fn an_answer_without_the_call_is_recorded_and_refuses_the_hire() {
    let w = world_where(Support::Unknown).await;
    w.model.mock.push(MockStep::Text("The code is 42.".into()));
    let ToolCheckRun::Checked { tested } = w.check().await else {
        panic!("expected a result");
    };
    assert!(!tested.passed);
    assert_eq!(w.sent(), 1, "not asked again");
    let after = w.option().await;
    assert_eq!(after.tools_tested, Some(tested));
    assert!(!after.eligible && !after.unrated_choice);
    assert!(after.can_check_tools, "only the owner may ask again");
    assert!(w.hire().await.is_err());

    // Asked again by the owner, the newer answer counts.
    w.model.calls_tools.store(true, Ordering::SeqCst);
    assert!(matches!(w.check().await, ToolCheckRun::Checked { tested } if tested.passed));
    assert!(w.option().await.unrated_choice);
}

#[tokio::test]
async fn a_failed_or_cut_short_request_says_nothing_about_the_model() {
    let w = world_where(Support::Unknown).await;
    w.model
        .mock
        .push(MockStep::Fail(ProviderError::RateLimited {
            retry_after: None,
        }));
    w.model.mock.push(MockStep::Respond(ChatResponse {
        model: "m".into(),
        message: Message {
            role: Role::Assistant,
            content: vec![],
        },
        stop_reason: StopReason::MaxTokens,
        usage: Usage::default(),
    }));
    for expected in [AiSkip::Failed, AiSkip::Unusable] {
        let ToolCheckRun::NotChecked {
            why, request_sent, ..
        } = w.check().await
        else {
            panic!("nothing was learned");
        };
        assert_eq!((why, request_sent), (expected, true));
    }
    assert_eq!(w.sent(), 2, "one request per click");
    assert!(w.option().await.tools_tested.is_none());
    assert_eq!(w.audited().await.len(), 2);
}

#[tokio::test]
async fn only_a_person_and_only_when_nobody_knows() {
    let w = world_where(Support::Unknown).await;
    for actor in [Actor::System, Actor::Employee(EmployeeId::new())] {
        assert!(matches!(
            w.core.check_model_tools(&actor, &w.request()).await,
            Err(CoreError::PermissionDenied(_))
        ));
    }
    assert_eq!(w.sent(), 0);
    for tools in [Support::Yes, Support::No] {
        let w = world_where(tools).await;
        assert!(!w.option().await.can_check_tools);
        assert!(matches!(
            w.core.check_model_tools(&w.owner, &w.request()).await,
            Err(CoreError::Invalid(_))
        ));
        assert_eq!(w.sent(), 0);
    }
}

#[tokio::test]
async fn stops_pauses_and_limits_prevent_the_request() {
    let w = world_where(Support::Unknown).await;
    let skipped = async || match w.check().await {
        ToolCheckRun::NotChecked {
            why, request_sent, ..
        } => (why, request_sent),
        other => panic!("expected no request, got {other:?}"),
    };
    w.core.set_emergency_stop(true).await.unwrap();
    assert_eq!(skipped().await, (AiSkip::EmergencyStop, false));
    w.core.set_emergency_stop(false).await.unwrap();
    let scope = Scope {
        company: w.company,
        employee: None,
    };
    w.core
        .budget
        .set_cap(
            scope,
            Period::Daily,
            Limit::Tokens { tokens: 100 },
            &w.owner,
        )
        .await
        .unwrap();
    assert_eq!(skipped().await, (AiSkip::NoBoss, false));
    let boss = aai_org::NewEmployee::new(w.company, "Ada", "CEO", aai_org::RoleKind::Ceo);
    w.core.org.hire_employee(boss).await.unwrap();
    assert_eq!(skipped().await, (AiSkip::SpendingLimit, false));
    w.core
        .org
        .pause(aai_org::PauseScope::Company(w.company), "holiday", &w.owner)
        .await
        .unwrap();
    assert_eq!(skipped().await, (AiSkip::Paused, false));
    assert_eq!(w.sent(), 0);
}

#[tokio::test]
async fn a_personal_plan_answers_only_its_owner() {
    let w = world_where(Support::Unknown).await;
    w.make_it_a_plan().await;
    let option = w.option().await;
    assert!(option.can_check_tools);
    assert_eq!(option.check_cost, Some(CheckCost::Plan));
    let admin = w.admin().await;

    // The admin's click on the tool check is refused, and says why.
    let refused = w.core.check_model_tools(&admin, &w.request()).await;
    let Err(CoreError::PermissionDenied(why)) = refused else {
        panic!("expected a refusal, got {refused:?}");
    };
    assert!(why.contains("Only the owner"), "{why}");

    // So is the admin's chat on it.
    let chat = w
        .core
        .conversations()
        .create(NewConversation::default())
        .await
        .unwrap()
        .id;
    let turn = TurnRequest {
        request_id: uuid::Uuid::now_v7().to_string(),
        conversation_id: chat,
        text: Some("hello".into()),
        account_id: w.chosen.account_id,
        model_id: "m".into(),
        attachments: vec![],
        older_files_ok: false,
    };
    let refused = w.core.run_turn_as(&admin, turn, |_| {}).await;
    let Err(CoreError::PermissionDenied(why)) = refused else {
        panic!("expected a refusal, got {refused:?}");
    };
    assert!(why.contains("Only the owner"), "{why}");
    assert_eq!(w.sent(), 0, "nothing reached the plan");

    // The owner's own click is not refused for who they are.
    assert!(
        w.core
            .check_model_tools(&w.owner, &w.request())
            .await
            .is_ok()
    );
}

#[tokio::test]
async fn moving_the_account_to_another_server_forgets_what_was_checked() {
    let w = world_where(Support::Unknown).await;
    w.model.calls_tools.store(true, Ordering::SeqCst);
    assert!(matches!(w.check().await, ToolCheckRun::Checked { .. }));
    aai_storage::sqlx::query(
        "INSERT INTO model_probes (account_id, provider, model_id, started_at, finished_at, \
         tools, structured_output, context_bound, report) \
         VALUES (?1, 'mock', 'm', '2026-12-20T00:00:00Z', '2026-12-20T00:00:01Z', 'passed', 'passed', 8000, '{}')",
    )
    .bind(w.chosen.account_id.to_string())
    .execute(w.core.db.pool())
    .await
    .unwrap();
    assert_eq!(w.stored_checks().await, (1, 1));

    // A new name changes nothing about the model.
    let rename = AccountPatch {
        display_name: Some("Renamed".into()),
        ..Default::default()
    };
    w.core
        .gateway
        .update_account(w.chosen.account_id, rename)
        .await
        .unwrap();
    assert_eq!(w.stored_checks().await, (1, 1));

    // Another server may serve another model under the same name.
    let moved = AccountPatch {
        base_url: Some(Some("http://127.0.0.1:9/v1".into())),
        ..Default::default()
    };
    w.core
        .gateway
        .update_account(w.chosen.account_id, moved)
        .await
        .unwrap();
    assert_eq!(w.stored_checks().await, (0, 0));
}

#[tokio::test]
async fn the_cost_of_a_check_is_said_before_the_click() {
    // The mock runs on this computer, so a check costs nothing.
    let w = world_where(Support::Unknown).await;
    assert_eq!(w.option().await.check_cost, Some(CheckCost::Free));
    assert_eq!(w.sent(), 0, "estimating asks nothing");
    let w = world_where(Support::Yes).await;
    assert_eq!(w.option().await.check_cost, None, "nothing to check");
}
