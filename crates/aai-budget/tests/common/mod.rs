//! Shared test fixture: an in-memory database with one company, two
//! employees, a task, and a second company; a gate with a settable clock.

#![allow(dead_code)]

use aai_budget::{BudgetGate, Limit, Money, Period, Scope};
use aai_security::{
    Actor, CompanyScope, MemoryKeyProvider, NewCredential, NewUser, Role, Secret, SecurityService,
    SessionAuthority,
};

const PASSWORD: &str = "budget-test-passphrase";
use aai_core::id::{CompanyId, EmployeeId, TaskId};
use aai_storage::{Db, ts};
use chrono::{DateTime, FixedOffset, Utc};
use std::sync::{Arc, Mutex};

pub struct Fixture {
    pub db: Db,
    pub gate: BudgetGate,
    pub company: CompanyId,
    pub alice: EmployeeId,
    pub bob: EmployeeId,
    pub task: TaskId,
    pub other_company: CompanyId,
    pub outsider: EmployeeId,
    /// The owner, from a real unlocked session.
    pub owner: Actor,
    clock: Arc<Mutex<DateTime<Utc>>>,
}

pub fn at(s: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc)
}

pub fn dollars(d: i64) -> Limit {
    Limit::Money {
        amount: Money::usd_cents(d * 100).unwrap(),
    }
}

pub fn micros(dollars: f64) -> i64 {
    (dollars * 1_000_000.0).round() as i64
}

/// Successful request figures for [`Fixture::usage`].
pub struct Use {
    pub at: &'static str,
    pub employee: Option<EmployeeId>,
    pub task: Option<TaskId>,
    pub cost: Option<f64>,
    pub tokens: Option<(i64, i64)>,
    pub success: bool,
}

impl Fixture {
    /// Unlocked installation: the owner is the only person.
    pub async fn new() -> Self {
        Self::build(false).await.0
    }

    /// App lock on, with more users: returns the fixture and the session
    /// authority so tests can add people and sign them in.
    pub async fn locked() -> (Self, SessionAuthority) {
        Self::build(true).await
    }

    /// Create a user with `role` and `scope` and sign them in.
    pub async fn person(
        &self,
        authority: &SessionAuthority,
        name: &str,
        role: Role,
        scope: CompanyScope,
    ) -> Actor {
        let user = authority
            .service()
            .create_user(
                &self.owner,
                NewUser {
                    display_name: name.into(),
                    role,
                    scope,
                    credential: NewCredential::password(PASSWORD),
                },
            )
            .await
            .unwrap();
        authority
            .login(user.id, &Secret::from(PASSWORD))
            .await
            .unwrap()
            .0
            .actor()
    }

    async fn build(locked: bool) -> (Self, SessionAuthority) {
        let db = Db::open_in_memory().await.unwrap();
        let company = CompanyId::new();
        let other_company = CompanyId::new();
        let (alice, bob, outsider) = (EmployeeId::new(), EmployeeId::new(), EmployeeId::new());
        let task = TaskId::new();
        let now = "2026-03-01T00:00:00Z";
        for c in [company, other_company] {
            sqlx::query(
                "INSERT INTO companies (id, name, created_at, updated_at) VALUES (?, 'Co', ?, ?)",
            )
            .bind(c.to_string())
            .bind(now)
            .bind(now)
            .execute(db.pool())
            .await
            .unwrap();
        }
        for (e, c) in [(alice, company), (bob, company), (outsider, other_company)] {
            sqlx::query(
                "INSERT INTO employees (id, company_id, name, title, role_kind, status, created_at)
                 VALUES (?, ?, 'E', 'T', 'specialist', 'active', ?)",
            )
            .bind(e.to_string())
            .bind(c.to_string())
            .bind(now)
            .execute(db.pool())
            .await
            .unwrap();
        }
        sqlx::query(
            "INSERT INTO tasks (id, company_id, title, priority, status, created_at, updated_at)
             VALUES (?, ?, 'Task', 'normal', 'open', ?, ?)",
        )
        .bind(task.to_string())
        .bind(company.to_string())
        .bind(now)
        .bind(now)
        .execute(db.pool())
        .await
        .unwrap();
        let security = SecurityService::new(
            db.clone(),
            aai_core::EventBus::new(16),
            Arc::new(MemoryKeyProvider::new()),
        );
        let authority = security.take_session_authority().unwrap();
        let owner = if locked {
            let boot = authority
                .bootstrap_owner("Owner", Some(NewCredential::password(PASSWORD)))
                .await
                .unwrap();
            authority
                .login(boot.owner.id, &Secret::from(PASSWORD))
                .await
                .unwrap()
                .0
                .actor()
        } else {
            authority.bootstrap_owner("Owner", None).await.unwrap();
            authority.start_unlocked_session().await.unwrap().0.actor()
        };
        let clock = Arc::new(Mutex::new(at("2026-03-15T12:00:00Z")));
        let c = clock.clone();
        let gate = BudgetGate::new(db.pool().clone(), FixedOffset::east_opt(0).unwrap())
            .with_clock(Arc::new(move || *c.lock().unwrap()));
        let f = Self {
            db,
            gate,
            company,
            alice,
            bob,
            task,
            other_company,
            outsider,
            owner,
            clock,
        };
        (f, authority)
    }

    pub fn owner_id(&self) -> String {
        self.owner.human().unwrap().user_id().to_string()
    }

    pub fn set_now(&self, s: &str) {
        *self.clock.lock().unwrap() = at(s);
    }

    pub fn company_scope(&self) -> Scope {
        Scope::company(self.company)
    }

    pub fn alice_scope(&self) -> Scope {
        Scope::employee(self.company, self.alice)
    }

    pub async fn cap(&self, scope: Scope, period: Period, limit: Limit) {
        self.gate
            .set_cap(scope, period, limit, &self.owner)
            .await
            .unwrap();
    }

    /// Record one request the way the gateway does.
    pub async fn usage(&self, u: Use) {
        sqlx::query(
            "INSERT INTO model_usage (id, at, account_id, model_id, employee_id, task_id, purpose,
                input_tokens, output_tokens, cost_usd, latency_ms, success)
             VALUES (?, ?, 'acct', 'model', ?, ?, 'test', ?, ?, ?, 10, ?)",
        )
        .bind(uuid::Uuid::now_v7().to_string())
        .bind(ts(at(u.at)))
        .bind(u.employee.map(|e| e.to_string()))
        .bind(u.task.map(|t| t.to_string()))
        .bind(u.tokens.map(|t| t.0))
        .bind(u.tokens.map(|t| t.1))
        .bind(u.cost)
        .bind(u.success)
        .execute(self.db.pool())
        .await
        .unwrap();
    }

    /// A successful, priced request by `employee` mid-month.
    pub async fn spend(&self, employee: EmployeeId, cost: f64) {
        self.usage(Use {
            at: "2026-03-10T09:00:00Z",
            employee: Some(employee),
            task: None,
            cost: Some(cost),
            tokens: Some((100, 50)),
            success: true,
        })
        .await;
    }

    pub async fn count(&self, table: &str) -> i64 {
        let sql = match table {
            "budget_incidents" => "SELECT COUNT(*) FROM budget_incidents",
            "budget_reservations" => "SELECT COUNT(*) FROM budget_reservations",
            "budget_caps" => "SELECT COUNT(*) FROM budget_caps",
            other => panic!("no count for {other}"),
        };
        let (n,): (i64,) = sqlx::query_as(sql).fetch_one(self.db.pool()).await.unwrap();
        n
    }
}
