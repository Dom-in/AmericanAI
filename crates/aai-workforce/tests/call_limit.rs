//! A job's own spending limit (`CallLimit`, used by "Own this result") and the
//! company's budget gate are both asked before a model call, the job's first.

use aai_budget::{BudgetGate, Estimate, Limit, Period, Scope};
use aai_core::EventBus;
use aai_gateway::*;
use aai_org::{NewCompany, NewEmployee, OrgService, RoleKind};
use aai_runtime::{FailureKind, ModelClient, ModelFailure, ModelNeeds, ModelRef};
use aai_security::{MemoryKeyProvider, SecurityService};
use aai_storage::Db;
use aai_workforce::*;
use async_trait::async_trait;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

/// Counts the calls that got past every limit; answers none of them.
#[derive(Default)]
struct Model(AtomicUsize);

#[async_trait]
impl ModelClient for Model {
    async fn select(
        &self,
        _: &ModelNeeds,
        _: u32,
        _: &[ModelRef],
    ) -> Result<ModelRef, ModelFailure> {
        unreachable!("these tests name the model")
    }

    async fn call(
        &self,
        _: &ModelRef,
        _: &ChatRequest,
        _: &CallContext,
    ) -> Result<ChatResponse, ModelFailure> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Err(ModelFailure::new(
            FailureKind::NoRoute,
            "reached",
            "reached",
        ))
    }
}

struct JobLimit {
    answer: Result<Option<String>, String>,
    asked: AtomicUsize,
}

#[async_trait]
impl CallLimit for JobLimit {
    async fn refuse(&self, _: &CallContext, _: &Estimate) -> Result<Option<String>, String> {
        self.asked.fetch_add(1, Ordering::SeqCst);
        self.answer.clone()
    }
}

/// The failure code of one call, and how often the job's limit and the model
/// were reached. `company_is_out` puts the company over its own cap.
async fn call(
    answer: Result<Option<String>, String>,
    company_is_out: bool,
) -> (String, usize, usize) {
    let db = Db::open_in_memory().await.unwrap();
    let bus = EventBus::new(64);
    let gateway = Gateway::new(&db, Arc::new(MemorySecretStore::default()), bus.clone());
    let gate = BudgetGate::new(db.pool().clone(), chrono::FixedOffset::east_opt(0).unwrap());
    let org = OrgService::new(db.clone(), bus.clone());
    let company = org
        .create_company(NewCompany::named("Studio"))
        .await
        .unwrap()
        .id;
    let ada = NewEmployee::new(company, "Ada", "Engineer", RoleKind::Specialist);
    let employee = org.hire_employee(ada).await.unwrap().id;
    if company_is_out {
        let security = SecurityService::new(db.clone(), bus, Arc::new(MemoryKeyProvider::new()));
        let authority = security.take_session_authority().unwrap();
        authority.bootstrap_owner("Owner", None).await.unwrap();
        let owner = authority.start_unlocked_session().await.unwrap().0.actor();
        let cap = Limit::Tokens { tokens: 1 };
        gate.set_cap(Scope::company(company), Period::Monthly, cap, &owner)
            .await
            .unwrap();
    }
    // The budget check reads the account to count what its adapter sends.
    let account = gateway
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
        .unwrap()
        .id;
    let model = Arc::new(Model::default());
    let limit = Arc::new(JobLimit {
        answer,
        asked: AtomicUsize::new(0),
    });
    let models =
        BudgetedModels::new(model.clone(), gate, gateway, &db).with_call_limit(limit.clone());
    let failure = models
        .call(
            &ModelRef {
                account_id: account,
                model_id: "m".into(),
                provider: "Mock".into(),
                context_window: None,
            },
            &ChatRequest::default(),
            &CallContext {
                employee_id: Some(employee),
                ..Default::default()
            },
        )
        .await
        .unwrap_err();
    (
        failure.code,
        limit.asked.load(Ordering::SeqCst),
        model.0.load(Ordering::SeqCst),
    )
}

#[tokio::test]
async fn the_job_spending_limit_refuses_the_call_before_any_model_is_reached() {
    let refused = call(Ok(Some("the job's limit is used up".into())), false).await;
    assert_eq!(refused, (CALL_LIMITED.to_string(), 1, 0));
}

#[tokio::test]
async fn a_call_the_job_limit_lets_through_is_still_judged_by_the_company_budget() {
    let blocked = call(Ok(None), true).await;
    assert_eq!(blocked, (BUDGET_BLOCKED.to_string(), 1, 0));
    let passed = call(Ok(None), false).await;
    assert_eq!(passed, ("reached".to_string(), 1, 1));
}

#[tokio::test]
async fn a_job_limit_that_cannot_be_checked_stops_the_call() {
    let unknown = call(Err("the database is locked".into()), false).await;
    assert_eq!(unknown, (BUDGET_CHECK_FAILED.to_string(), 1, 0));
}
