//! Under a spending cap an agent run's model request carries the output limit
//! the budget counted, so the estimate is a ceiling. Without a cap the
//! request is sent as it was. An answer cut off at its limit is recorded.

use aai_budget::{BudgetGate, Limit, Money, Period, Scope};
use aai_core::EventBus;
use aai_core::id::{CompanyId, EmployeeId};
use aai_gateway::*;
use aai_org::{NewCompany, NewEmployee, OrgService, RoleKind};
use aai_router::Router;
use aai_runtime::{
    AgentIdentity, AgentStatus, CutOff, Engine, EngineConfig, ModelNeeds, NoTools, Run, StartRun,
};
use aai_security::{Actor, MemoryKeyProvider, SecurityService};
use aai_storage::Db;
use aai_workforce::*;
use std::sync::Arc;

struct World {
    engine: Engine,
    gate: BudgetGate,
    mock: MockProvider,
    company: CompanyId,
    employee: EmployeeId,
    other: EmployeeId,
    owner: Actor,
}

/// Model "m", priced, giving at most `max_output` tokens in one answer.
async fn world(max_output: Option<u32>) -> World {
    let mut m = ModelInfo::basic("m");
    m.context_window = Some(1_000_000);
    m.max_output_tokens = max_output;
    m.pricing = Some(Pricing {
        input_per_mtok: 1.0,
        output_per_mtok: 2.0,
        source: InfoSource::User,
    });
    let mock = MockProvider::with_models(vec![m]);
    let db = Db::open_in_memory().await.unwrap();
    let bus = EventBus::new(4096);
    let gw = Gateway::new(&db, Arc::new(MemorySecretStore::default()), bus.clone());
    let router = Router::new(&db, gw.clone(), bus.clone());
    let gate = BudgetGate::new(db.pool().clone(), chrono::FixedOffset::east_opt(0).unwrap());
    let models = BudgetedModels::new(
        Arc::new(RoutedModels::new(&db, router)),
        gate.clone(),
        gw.clone(),
        &db,
    );
    let engine = Engine::new(
        &db,
        bus.clone(),
        Arc::new(models),
        Arc::new(NoTools),
        Arc::new(|_: &Run| None::<String>),
        EngineConfig::default(),
    );
    let acc = gw
        .add_account(NewAccount {
            provider: ProviderKind::Mock,
            display_name: "Main".into(),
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

    let org = OrgService::new(db.clone(), bus.clone());
    let company = org
        .create_company(NewCompany::named("Studio"))
        .await
        .unwrap()
        .id;
    let hire = |name: &'static str| {
        let org = org.clone();
        async move {
            org.hire_employee(NewEmployee::new(
                company,
                name,
                "Engineer",
                RoleKind::Specialist,
            ))
            .await
            .unwrap()
            .id
        }
    };
    let (employee, other) = (hire("Ada").await, hire("Grace").await);
    let security = SecurityService::new(
        db.clone(),
        EventBus::new(16),
        Arc::new(MemoryKeyProvider::new()),
    );
    let authority = security.take_session_authority().unwrap();
    authority.bootstrap_owner("Owner", None).await.unwrap();
    let owner = authority.start_unlocked_session().await.unwrap().0.actor();
    World {
        engine,
        gate,
        mock,
        company,
        employee,
        other,
        owner,
    }
}

impl World {
    async fn cap(&self, scope: Scope, limit: Limit) {
        self.gate
            .set_cap(scope, Period::Monthly, limit, &self.owner)
            .await
            .unwrap();
    }

    async fn run(&self) -> Run {
        let run = self
            .engine
            .start(StartRun {
                employee_id: self.employee,
                company_id: Some(self.company),
                task_id: None,
                objective: "Write the summary".into(),
                identity: AgentIdentity {
                    name: "Ada".into(),
                    title: "Engineer".into(),
                    instructions: String::new(),
                },
                needs: ModelNeeds::default(),
            })
            .await
            .unwrap();
        self.engine.run(run.id).await.unwrap().run
    }

    fn sent_limit(&self) -> Option<u32> {
        self.mock.requests().last().unwrap().max_tokens
    }
}

fn dollars(d: i64) -> Limit {
    Limit::Money {
        amount: Money::usd_cents(d * 100).unwrap(),
    }
}

#[tokio::test]
async fn without_a_cap_the_request_is_sent_as_it_was() {
    let w = world(None).await;
    w.mock.push(MockStep::Text("Done.".into()));
    assert_eq!(w.run().await.status, AgentStatus::Completed);
    assert_eq!(w.sent_limit(), None);
}

#[tokio::test]
async fn under_a_company_cap_the_counted_limit_is_sent() {
    let w = world(None).await;
    w.cap(Scope::company(w.company), dollars(5)).await;
    w.mock.push(MockStep::Text("Done.".into()));
    assert_eq!(w.run().await.status, AgentStatus::Completed);
    assert_eq!(w.sent_limit(), Some(8192));
}

#[tokio::test]
async fn the_limit_is_never_above_what_the_model_gives() {
    let w = world(Some(4_000)).await;
    w.cap(Scope::company(w.company), dollars(5)).await;
    w.mock.push(MockStep::Text("Done.".into()));
    assert_eq!(w.run().await.status, AgentStatus::Completed);
    assert_eq!(w.sent_limit(), Some(4_000));
}

#[tokio::test]
async fn only_the_employees_own_cap_or_the_companys_applies() {
    let w = world(None).await;
    let other = Scope {
        company: w.company,
        employee: Some(w.other),
    };
    w.cap(other, dollars(5)).await;
    w.mock.push(MockStep::Text("Done.".into()));
    assert_eq!(w.run().await.status, AgentStatus::Completed);
    assert_eq!(
        w.sent_limit(),
        None,
        "another employee's cap does not apply"
    );

    let own = Scope {
        company: w.company,
        employee: Some(w.employee),
    };
    w.cap(own, dollars(5)).await;
    w.mock.push(MockStep::Text("Done.".into()));
    assert_eq!(w.run().await.status, AgentStatus::Completed);
    assert_eq!(w.sent_limit(), Some(8192));
}

/// The cap counts the 8,192 that is sent, not the smaller reserve: a token
/// cap that the reserve would fit under stops the run before the model.
#[tokio::test]
async fn the_cap_counts_the_limit_that_is_sent() {
    let w = world(None).await;
    w.cap(Scope::company(w.company), Limit::Tokens { tokens: 6_000 })
        .await;
    let run = w.run().await;
    assert_eq!(run.status, AgentStatus::WaitingForResources);
    assert!(w.mock.requests().is_empty(), "the model must not be called");
}

#[tokio::test]
async fn an_answer_cut_off_at_its_limit_is_recorded() {
    let w = world(None).await;
    w.cap(Scope::company(w.company), dollars(5)).await;
    w.mock.push(MockStep::Respond(ChatResponse {
        model: "m".into(),
        message: Message::assistant("The summary starts here and"),
        stop_reason: StopReason::MaxTokens,
        usage: Usage {
            output_tokens: Some(8192),
            ..Default::default()
        },
    }));
    let run = w.run().await;
    assert_eq!(
        run.state.cut_offs,
        [CutOff {
            step: 1,
            output_tokens: Some(8192)
        }]
    );
}
