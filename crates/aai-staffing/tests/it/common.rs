//! Shared fixtures.
#![allow(dead_code)]

use aai_core::EventBus;
use aai_core::id::{AccountId, CompanyId, EmployeeId};
use aai_staffing::{
    AvailableModel, Capabilities, ModelFacts, ModelKey, PolicySnapshot, Position, Price,
    Requirements, StaffingSubject, Support, Tier, TierBook, UnratedOverride, facts_by_key,
};
use aai_storage::Db;

pub const INSERT_COMPANY: &str =
    "INSERT INTO companies (id, name, created_at, updated_at) VALUES (?, 'Acme', 'now', 'now')";
pub const INSERT_EMPLOYEE: &str =
    "INSERT INTO employees (id, company_id, name, title, role_kind, status, created_at)
     VALUES (?, ?, ?, 'Title', ?, 'active', 'now')";

pub fn key(provider: &str, model: &str) -> ModelKey {
    ModelKey::new(provider, model)
}

pub fn full_caps() -> Capabilities {
    Capabilities {
        tools: Support::Yes,
        reasoning: Support::Yes,
        structured_output: Support::Yes,
        vision: Support::Yes,
    }
}

/// A capable model on a fresh account.
pub fn model(provider: &str, id: &str, price: Price) -> AvailableModel {
    model_on(AccountId::new(), provider, id, price)
}

pub fn model_on(account: AccountId, provider: &str, id: &str, price: Price) -> AvailableModel {
    AvailableModel {
        account_id: account,
        account_name: format!("{provider} account"),
        provider_name: provider.to_uppercase(),
        facts: ModelFacts {
            key: key(provider, id),
            display_name: id.into(),
            local: matches!(price, Price::Local),
            capabilities: full_caps(),
            context_window: Some(200_000),
            price,
            probe: None,
        },
    }
}

pub fn subject(position: Position) -> StaffingSubject {
    subject_in(CompanyId::new(), position)
}

pub fn subject_in(company: CompanyId, position: Position) -> StaffingSubject {
    StaffingSubject {
        employee_id: EmployeeId::new(),
        company_id: company,
        name: format!("The {position}"),
        position,
        uses_tools: true,
        needs_vision: false,
    }
}

pub fn book(rated: &[(&ModelKey, Tier)]) -> TierBook {
    let mut b = TierBook::new();
    for (k, t) in rated {
        b.set((*k).clone(), *t);
    }
    b
}

pub fn snapshot(
    tiers: TierBook,
    available: &[AvailableModel],
    subjects: &[&StaffingSubject],
    overrides: Vec<UnratedOverride>,
) -> PolicySnapshot {
    PolicySnapshot {
        requirements: Requirements::default(),
        tiers,
        overrides,
        subjects: subjects
            .iter()
            .map(|s| (s.employee_id, (*s).clone()))
            .collect(),
        facts: facts_by_key(available),
    }
}

/// A real human actor (unlocked owner session) from a separate security DB.
pub async fn human_owner() -> aai_security::Actor {
    let db = Db::open_in_memory().await.expect("security database");
    let svc = aai_security::SecurityService::new(
        db,
        EventBus::new(16),
        std::sync::Arc::new(aai_security::MemoryKeyProvider::new()),
    );
    let authority = svc.take_session_authority().expect("session authority");
    authority
        .bootstrap_owner("Owner", None)
        .await
        .expect("bootstrap owner");
    let (session, _token) = authority
        .start_unlocked_session()
        .await
        .expect("unlocked session");
    session.actor()
}

/// A database with the subjects' company and employee rows.
pub async fn db_with(subjects: &[&StaffingSubject]) -> Db {
    let db = Db::open_in_memory().await.expect("database");
    let mut companies = Vec::new();
    for s in subjects {
        if !companies.contains(&s.company_id) {
            sqlx::query(INSERT_COMPANY)
                .bind(s.company_id.to_string())
                .execute(db.pool())
                .await
                .expect("company");
            companies.push(s.company_id);
        }
        sqlx::query(INSERT_EMPLOYEE)
            .bind(s.employee_id.to_string())
            .bind(s.company_id.to_string())
            .bind(&s.name)
            .bind(s.position.as_str())
            .execute(db.pool())
            .await
            .expect("employee");
    }
    db
}
