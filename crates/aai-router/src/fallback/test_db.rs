//! Shared fixture for the store tests: an in-memory database (one
//! connection), one mock account, and a helper to add an employee.

use super::{BreakerStore, StateStore};
use crate::request::Objective;
use crate::scoring::{ScoreBreakdown, ScoringWeights};
use crate::selection::Candidate;
use aai_core::EventBus;
use aai_core::id::{AccountId, CompanyId, EmployeeId};
use aai_gateway::{Gateway, MemorySecretStore, NewAccount, ProviderKind};
use aai_storage::{Db, ts};
use chrono::{DateTime, Utc};
use std::sync::Arc;

pub(crate) struct Fixture {
    pub db: Db,
    pub breakers: BreakerStore,
    pub states: StateStore,
    pub account: AccountId,
}

pub(crate) async fn fixture() -> Fixture {
    let db = Db::open_in_memory().await.unwrap();
    let gateway = Gateway::new(
        &db,
        Arc::new(MemorySecretStore::default()),
        EventBus::new(8),
    );
    let account = gateway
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
        .unwrap()
        .id;
    Fixture {
        breakers: BreakerStore::new(db.pool().clone()),
        states: StateStore::new(db.pool().clone()),
        db,
        account,
    }
}

/// Employees belong to another crate; a minimal row satisfies the foreign key.
pub(crate) async fn employee(db: &Db) -> EmployeeId {
    let (company, employee) = (CompanyId::new(), EmployeeId::new());
    let now = ts(aai_core::now());
    sqlx::query("INSERT INTO companies (id, name, created_at, updated_at) VALUES (?, 'Co', ?, ?)")
        .bind(company.to_string())
        .bind(&now)
        .bind(&now)
        .execute(db.pool())
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO employees (id, company_id, name, title, role_kind, status, created_at)
         VALUES (?, ?, 'Ada', 'Engineer', 'specialist', 'idle', ?)",
    )
    .bind(employee.to_string())
    .bind(company.to_string())
    .bind(&now)
    .execute(db.pool())
    .await
    .unwrap();
    employee
}

pub(crate) fn at(s: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc)
}

pub(crate) fn candidate(account: AccountId, provider: ProviderKind, model: &str) -> Candidate {
    Candidate {
        account_id: account,
        model_id: model.into(),
        account_name: format!("acct {model}"),
        model_name: model.into(),
        provider,
        local: false,
        context_window: None,
        max_output_tokens: None,
        pricing: None,
        estimated_cost_usd: None,
        tier: None,
        pinned: false,
        capability_certain: true,
        needs_context_fitting: false,
        score: 0.5,
        breakdown: ScoreBreakdown {
            capability: 0.0,
            tier_fit: 0.0,
            cost: 0.0,
            speed: 0.0,
            reliability: 0.0,
            priority: 0.0,
            strengths: 0.0,
            health: 0.0,
            preferred: 0.0,
            weights: ScoringWeights::for_objective(Objective::Balanced),
            total: 0.5,
        },
        reasons: vec![],
    }
}
