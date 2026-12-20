//! The budget gate in front of agent runs: a run over a company's cap waits
//! (and never reaches the model); a run under it works as before.

use aai_budget::{BudgetGate, CheckInAnswer, Limit, Money, Period, Scope};
use aai_core::id::{AccountId, CompanyId, EmployeeId, TaskId};
use aai_core::{EventBus, EventKind};
use aai_gateway::*;
use aai_org::{NewCompany, NewEmployee, OrgService, RoleKind};
use aai_router::Router;
use aai_runtime::{
    AgentIdentity, AgentStatus, Engine, EngineConfig, ModelNeeds, NoTools, Run, StartRun,
};
use aai_security::{Actor, MemoryKeyProvider, SecurityService};
use aai_storage::Db;
use aai_workforce::*;
use std::sync::Arc;

struct World {
    db: Db,
    bus: EventBus,
    engine: Engine,
    gate: BudgetGate,
    gw: Gateway,
    account: AccountId,
    mock: MockProvider,
    company: CompanyId,
    employee: EmployeeId,
    owner: Actor,
}

/// The mock's model "m" is priced at zero (a local model).
async fn world() -> World {
    world_with(MockProvider::new(&["m"])).await
}

/// Model "m" with no known price, as on most subscription accounts.
async fn unpriced_world() -> World {
    let mut m = ModelInfo::basic("m");
    m.context_window = Some(32_000);
    m.pricing = None;
    world_with(MockProvider::with_models(vec![m])).await
}

async fn world_with(mock: MockProvider) -> World {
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
    )
    .with_events(bus.clone());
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
    let employee = org
        .hire_employee(NewEmployee::new(
            company,
            "Ada",
            "Engineer",
            RoleKind::Specialist,
        ))
        .await
        .unwrap()
        .id;

    let security = SecurityService::new(
        db.clone(),
        EventBus::new(16),
        Arc::new(MemoryKeyProvider::new()),
    );
    let authority = security.take_session_authority().unwrap();
    authority.bootstrap_owner("Owner", None).await.unwrap();
    let owner = authority.start_unlocked_session().await.unwrap().0.actor();

    World {
        db,
        bus,
        engine,
        gate,
        gw,
        account: acc.id,
        mock,
        company,
        employee,
        owner,
    }
}

impl World {
    async fn cap(&self, limit: Limit) {
        self.gate
            .set_cap(
                Scope::company(self.company),
                Period::Monthly,
                limit,
                &self.owner,
            )
            .await
            .unwrap();
    }

    async fn price(&self) {
        self.gw
            .set_model_overrides(
                self.account,
                "m",
                &ModelOverrides {
                    pricing: Some(Pricing {
                        input_per_mtok: 1.0,
                        output_per_mtok: 2.0,
                        source: InfoSource::User,
                    }),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
    }

    /// A task of the company that has already cost `usd`.
    async fn task_with_spend(&self, usd: f64) -> TaskId {
        let task = TaskId::new();
        let now = aai_storage::ts(aai_core::now());
        sqlx::query(
            "INSERT INTO tasks (id, company_id, title, priority, status, created_at, updated_at)
             VALUES (?, ?, 'Report', 'normal', 'in_progress', ?, ?)",
        )
        .bind(task.to_string())
        .bind(self.company.to_string())
        .bind(&now)
        .bind(&now)
        .execute(self.db.pool())
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO model_usage (id, at, account_id, model_id, task_id, purpose,
                input_tokens, output_tokens, cost_usd, latency_ms, success)
             VALUES (?, ?, ?, 'm', ?, 'test', 10, 10, ?, 1, 1)",
        )
        .bind(TaskId::new().to_string())
        .bind(&now)
        .bind(self.account.to_string())
        .bind(task.to_string())
        .bind(usd)
        .execute(self.db.pool())
        .await
        .unwrap();
        task
    }

    async fn run(&self) -> Run {
        self.run_for(None).await
    }

    async fn run_for(&self, task_id: Option<TaskId>) -> Run {
        self.mock.push(MockStep::Text("Done.".into()));
        let run = self
            .engine
            .start(StartRun {
                employee_id: self.employee,
                company_id: Some(self.company),
                task_id,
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
}

fn dollars(d: i64) -> Limit {
    Limit::Money {
        amount: Money::usd_cents(d * 100).unwrap(),
    }
}

#[tokio::test]
async fn without_a_cap_the_run_works() {
    let w = world().await;
    let run = w.run().await;
    assert_eq!(run.status, AgentStatus::Completed);
    assert_eq!(w.mock.requests().len(), 1);
}

#[tokio::test]
async fn under_a_priced_money_cap_the_run_works() {
    let w = world().await;
    w.price().await;
    w.cap(dollars(5)).await;
    let run = w.run().await;
    assert_eq!(run.status, AgentStatus::Completed);
    assert_eq!(w.mock.requests().len(), 1);
}

#[tokio::test]
async fn over_a_token_cap_the_run_waits_and_the_model_is_never_called() {
    let w = world().await;
    let mut events = w.bus.subscribe();
    w.cap(Limit::Tokens { tokens: 10 }).await;

    let run = w.run().await;

    assert_eq!(run.status, AgentStatus::WaitingForResources);
    assert!(w.mock.requests().is_empty(), "the model must not be called");
    assert_eq!(
        run.state.model_switches, 0,
        "a budget block is not a model problem"
    );
    // It wakes when the month resets.
    let retry_at = run.state.retry_at.expect("a hard stop has a resume time");
    assert!(retry_at > aai_core::now());
    assert!(run.state.status_reason.is_some());

    let mut blocked = 0;
    while let Ok(e) = events.try_recv() {
        if e.kind == EventKind::BudgetBlocked {
            assert_eq!(e.payload["company_id"], w.company.to_string());
            blocked += 1;
        }
    }
    assert_eq!(blocked, 1, "one event for the newly opened incident");
}

#[tokio::test]
async fn an_unpriced_model_under_a_money_cap_waits_for_the_owner() {
    let w = unpriced_world().await;
    w.cap(dollars(5)).await;

    let run = w.run().await;

    assert_eq!(run.status, AgentStatus::WaitingForResources);
    assert!(w.mock.requests().is_empty());
    // Only the owner can unblock unpriced usage: no automatic resume time.
    assert!(
        run.state.retry_at.is_none(),
        "retry_at = {:?}, reason = {:?}",
        run.state.retry_at,
        run.state.status_reason
    );
}

#[tokio::test]
async fn allowing_unpriced_usage_lets_the_run_through() {
    let w = unpriced_world().await;
    w.cap(dollars(5)).await;
    w.gate
        .set_allow_unpriced(w.company, true, &w.owner)
        .await
        .unwrap();

    let run = w.run().await;

    assert_eq!(run.status, AgentStatus::Completed);
    assert_eq!(w.mock.requests().len(), 1);
}

#[tokio::test]
async fn a_task_past_the_check_in_amount_asks_once_and_goes_on_when_told() {
    let w = world().await;
    w.gate
        .set_check_in_amount(w.company, Some(Money::usd_cents(100).unwrap()), &w.owner)
        .await
        .unwrap();
    let task = w.task_with_spend(1.5).await;
    let mut events = w.bus.subscribe();

    let run = w.run_for(Some(task)).await;
    assert_eq!(run.status, AgentStatus::WaitingForResources);
    assert!(run.state.retry_at.is_none(), "only the owner can answer");
    let reason = run.state.status_reason.clone().unwrap();
    assert!(reason.contains("1.50 USD"), "{reason}");
    // A retry before the answer asks nothing new and still calls no model.
    let run = w.engine.run(run.id).await.unwrap().run;
    assert_eq!(run.status, AgentStatus::WaitingForResources);
    assert!(w.mock.requests().is_empty(), "the model must not be called");
    let mut asked = 0;
    while let Ok(e) = events.try_recv() {
        if e.kind == EventKind::BudgetBlocked {
            assert_eq!(e.payload["task_id"], task.to_string());
            asked += 1;
        }
    }
    assert_eq!(asked, 1, "the owner is told once");

    w.gate
        .answer_check_in(task, CheckInAnswer::KeepGoing, &w.owner)
        .await
        .unwrap();
    let run = w.engine.run(run.id).await.unwrap().run;
    assert_eq!(run.status, AgentStatus::Completed);
    assert_eq!(w.mock.requests().len(), 1);
}
