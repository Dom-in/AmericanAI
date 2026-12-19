//! A small world for the routing and proposal tests: a real in-memory
//! database (one connection), the real organisation and task engine, and
//! the router over a scripted mock model.

#![allow(dead_code)]

use aai_assistant::*;
use aai_core::EventBus;
use aai_core::id::{CompanyId, EmployeeId};
use aai_gateway::*;
use aai_org::{NewCompany, NewEmployee, OrgService, RoleKind};
use aai_router::Router;
use aai_storage::Db;
use aai_tasks::TaskService;
use serde_json::Value;
use std::sync::Arc;

pub struct World {
    pub db: Db,
    pub bus: EventBus,
    pub tasks: TaskService,
    pub org: OrgService,
    pub router: Router,
    pub mock: MockProvider,
    pub acme: CompanyId,
    pub beta: CompanyId,
    pub ceo: EmployeeId,
    pub ada: EmployeeId,
}

pub async fn world() -> World {
    let db = Db::open_in_memory().await.unwrap();
    let bus = EventBus::new(4096);
    let gw = Gateway::new(&db, Arc::new(MemorySecretStore::default()), bus.clone());
    let router = Router::new(&db, gw.clone(), bus.clone());
    let mock = MockProvider::new(&["mock-model"]);
    let acc = gw
        .add_account(NewAccount {
            provider: ProviderKind::Mock,
            display_name: "Mock".into(),
            base_url: None,
            api_key: None,
            account_group: None,
            priority: Some(1),
            monthly_limit_usd: None,
        })
        .await
        .unwrap();
    gw.install_provider(acc.id, Arc::new(mock.clone()));
    gw.discover_models(acc.id).await.unwrap();
    let tasks = TaskService::new(db.clone(), bus.clone());
    let org = OrgService::new(db.clone(), bus.clone());
    let mut a = NewCompany::named("Acme Studio");
    a.description = "Websites and launch copy.".into();
    a.monthly_budget_usd = Some(100.0);
    let acme = org.create_company(a).await.unwrap().id;
    let beta = org
        .create_company(NewCompany::named("Beta Labs"))
        .await
        .unwrap()
        .id;
    let mut ada = NewEmployee::new(acme, "Ada", "Developer", RoleKind::Specialist);
    ada.description = "Builds the website.".into();
    let ada = org.hire_employee(ada).await.unwrap().id;
    let ceo = org
        .hire_employee(NewEmployee::new(acme, "Grace", "CEO", RoleKind::Ceo))
        .await
        .unwrap()
        .id;
    World {
        db,
        bus,
        tasks,
        org,
        router,
        mock,
        acme,
        beta,
        ceo,
        ada,
    }
}

impl World {
    pub fn builder(&self) -> AssistantBuilder {
        Assistant::builder(
            self.db.clone(),
            self.bus.clone(),
            self.router.clone(),
            self.tasks.clone(),
            self.org.clone(),
        )
    }

    pub fn assistant(&self) -> Assistant {
        self.builder().build()
    }

    /// The model's next answer: these tool calls.
    pub fn script(&self, calls: &[(&str, Value)]) {
        self.mock.push(MockStep::Respond(ChatResponse {
            model: "mock-model".into(),
            message: Message {
                role: aai_gateway::Role::Assistant,
                content: calls
                    .iter()
                    .enumerate()
                    .map(|(i, (name, args))| ContentPart::ToolCall {
                        id: format!("c{i}"),
                        name: name.to_string(),
                        arguments: args.clone(),
                    })
                    .collect(),
            },
            stop_reason: StopReason::ToolUse,
            usage: Usage {
                input_tokens: Some(10),
                output_tokens: Some(5),
                ..Default::default()
            },
        }));
    }

    /// A human owner, from a real unlocked session.
    pub async fn owner(&self) -> aai_security::Actor {
        let security = aai_security::SecurityService::new(
            self.db.clone(),
            self.bus.clone(),
            Arc::new(aai_security::MemoryKeyProvider::new()),
        );
        let authority = security.take_session_authority().unwrap();
        authority.bootstrap_owner("Owner", None).await.unwrap();
        authority.start_unlocked_session().await.unwrap().0.actor()
    }
}
