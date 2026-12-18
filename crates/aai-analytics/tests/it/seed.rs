//! Seeding helpers: rows are written with plain SQL in exactly the shape the
//! owning crates write them, against the real migrations.

use aai_analytics::{AnalyticsService, TimeRange, UtcOffset};
use aai_core::id::{AccountId, CompanyId, DepartmentId, EmployeeId, ProjectId, RunId, TaskId};
use aai_storage::{Db, ts};
use chrono::{DateTime, Utc};
use serde_json::{Value, json};
use sqlx::SqlitePool;

pub fn at(s: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(s)
        .unwrap_or_else(|e| panic!("bad timestamp {s}: {e}"))
        .with_timezone(&Utc)
}

/// The "now" most tests run at: Friday 2026-03-20 12:00 UTC.
pub fn now() -> DateTime<Utc> {
    at("2026-03-20T12:00:00Z")
}

pub fn range(start: &str, end: &str) -> TimeRange {
    TimeRange::new(at(start), at(end), UtcOffset::UTC).unwrap()
}

/// All of March 2026, UTC.
pub fn march() -> TimeRange {
    range("2026-03-01T00:00:00Z", "2026-04-01T00:00:00Z")
}

pub struct World {
    pub db: Db,
    pub svc: AnalyticsService,
    pub company: CompanyId,
}

pub fn new_id() -> String {
    aai_core::id::EventId::new().to_string()
}

impl World {
    /// A database with one company, queried as of [`now`].
    pub async fn new() -> Self {
        let db = Db::open_in_memory().await.unwrap();
        let svc = AnalyticsService::as_of(db.clone(), now());
        let w = Self {
            db,
            svc,
            company: CompanyId::new(),
        };
        w.company_row(w.company, "Acme", None).await;
        w
    }

    pub fn pool(&self) -> &SqlitePool {
        self.db.pool()
    }

    pub async fn company_row(&self, id: CompanyId, name: &str, budget: Option<f64>) {
        sqlx::query(
            "INSERT INTO companies (id, name, monthly_budget_usd, created_at, updated_at) VALUES (?, ?, ?, ?, ?)",
        )
        .bind(id.to_string())
        .bind(name)
        .bind(budget)
        .bind(ts(at("2026-01-01T00:00:00Z")))
        .bind(ts(at("2026-01-01T00:00:00Z")))
        .execute(self.pool())
        .await
        .unwrap();
    }

    pub async fn set_company_budget(&self, budget: f64) {
        sqlx::query("UPDATE companies SET monthly_budget_usd = ? WHERE id = ?")
            .bind(budget)
            .bind(self.company.to_string())
            .execute(self.pool())
            .await
            .unwrap();
    }

    pub async fn department(&self, name: &str) -> DepartmentId {
        let id = DepartmentId::new();
        sqlx::query(
            "INSERT INTO departments (id, company_id, name, created_at) VALUES (?, ?, ?, ?)",
        )
        .bind(id.to_string())
        .bind(self.company.to_string())
        .bind(name)
        .bind(ts(at("2026-01-01T00:00:00Z")))
        .execute(self.pool())
        .await
        .unwrap();
        id
    }

    pub async fn employee(&self, name: &str, department: Option<DepartmentId>) -> EmployeeId {
        self.employee_in(self.company, name, department).await
    }

    pub async fn employee_in(
        &self,
        company: CompanyId,
        name: &str,
        department: Option<DepartmentId>,
    ) -> EmployeeId {
        let id = EmployeeId::new();
        sqlx::query(
            "INSERT INTO employees (id, company_id, department_id, name, title, role_kind, status, created_at)
             VALUES (?, ?, ?, ?, 'Engineer', 'specialist', 'available', ?)",
        )
        .bind(id.to_string())
        .bind(company.to_string())
        .bind(department.map(|d| d.to_string()))
        .bind(name)
        .bind(ts(at("2026-01-01T00:00:00Z")))
        .execute(self.pool())
        .await
        .unwrap();
        id
    }

    pub async fn project(&self, name: &str, status: &str, created: &str) -> ProjectId {
        let id = ProjectId::new();
        sqlx::query(
            "INSERT INTO projects (id, company_id, name, status, created_at, updated_at) VALUES (?, ?, ?, ?, ?, ?)",
        )
        .bind(id.to_string())
        .bind(self.company.to_string())
        .bind(name)
        .bind(status)
        .bind(ts(at(created)))
        .bind(ts(at(created)))
        .execute(self.pool())
        .await
        .unwrap();
        id
    }

    pub async fn task(&self, t: TaskSeed) -> TaskId {
        let id = TaskId::new();
        let mut spec = serde_json::Map::new();
        if let Some(e) = t.effort {
            spec.insert("estimated_effort".into(), json!(e));
        }
        if let Some(b) = t.budget_usd {
            spec.insert("budget_usd".into(), json!(b));
        }
        if let Some(k) = &t.kind {
            spec.insert("kind".into(), json!(k));
        }
        sqlx::query(
            "INSERT INTO tasks (id, company_id, project_id, parent_id, department_id, assignee_id, title,
                                priority, status, spec, deadline, created_at, updated_at, completed_at,
                                status_reason, milestone_id, started_at, status_changed_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(id.to_string())
        .bind(self.company.to_string())
        .bind(t.project.map(|p| p.to_string()))
        .bind(t.parent.map(|p| p.to_string()))
        .bind(t.department.map(|d| d.to_string()))
        .bind(t.assignee.map(|a| a.to_string()))
        .bind(&t.title)
        .bind(&t.priority)
        .bind(&t.status)
        .bind(Value::Object(spec).to_string())
        .bind(t.deadline.map(ts))
        .bind(ts(t.created))
        .bind(ts(t.created))
        .bind(t.completed.map(ts))
        .bind(t.reason.as_ref().map(|r| json!({"source": "manual", "message": r}).to_string()))
        .bind(&t.milestone)
        .bind(t.started.map(ts))
        .bind(t.status_changed.map(ts))
        .execute(self.pool())
        .await
        .unwrap();
        id
    }

    /// One `task_status_history` row.
    pub async fn history(&self, task: TaskId, from: Option<&str>, to: &str, when: &str) {
        sqlx::query(
            "INSERT INTO task_status_history (task_id, company_id, from_status, to_status, at, actor, cause, failure_category)
             VALUES (?, ?, ?, ?, ?, '{\"kind\":\"system\"}', 'transition', ?)",
        )
        .bind(task.to_string())
        .bind(self.company.to_string())
        .bind(from)
        .bind(to)
        .bind(ts(at(when)))
        .bind((to == "failed").then_some("tool"))
        .execute(self.pool())
        .await
        .unwrap();
    }

    pub async fn depends(&self, task: TaskId, on: TaskId) {
        sqlx::query("INSERT INTO task_dependencies (task_id, depends_on_id) VALUES (?, ?)")
            .bind(task.to_string())
            .bind(on.to_string())
            .execute(self.pool())
            .await
            .unwrap();
    }

    pub async fn milestone(
        &self,
        project: ProjectId,
        name: &str,
        due: Option<&str>,
        reached: Option<&str>,
    ) -> String {
        let id = new_id();
        sqlx::query(
            "INSERT INTO task_milestones (id, company_id, project_id, name, due_date, reached_at, created_at, updated_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&id)
        .bind(self.company.to_string())
        .bind(project.to_string())
        .bind(name)
        .bind(due.map(|d| ts(at(d))))
        .bind(reached.map(|d| ts(at(d))))
        .bind(ts(at("2026-01-01T00:00:00Z")))
        .bind(ts(at("2026-01-01T00:00:00Z")))
        .execute(self.pool())
        .await
        .unwrap();
        id
    }

    pub async fn account(&self, name: &str, provider: &str, limit: Option<f64>) -> AccountId {
        let id = AccountId::new();
        sqlx::query(
            "INSERT INTO provider_accounts (id, provider, display_name, auth_method, monthly_limit_usd, health, created_at, updated_at)
             VALUES (?, ?, ?, 'api_key', ?, ?, ?, ?)",
        )
        .bind(id.to_string())
        .bind(provider)
        .bind(name)
        .bind(limit)
        .bind(json!({"status": "healthy", "consecutive_failures": 0}).to_string())
        .bind(ts(at("2026-01-01T00:00:00Z")))
        .bind(ts(at("2026-01-01T00:00:00Z")))
        .execute(self.pool())
        .await
        .unwrap();
        id
    }

    pub async fn set_health(&self, account: AccountId, health: Value) {
        sqlx::query("UPDATE provider_accounts SET health = ? WHERE id = ?")
            .bind(health.to_string())
            .bind(account.to_string())
            .execute(self.pool())
            .await
            .unwrap();
    }

    /// Register a model with the given pricing provenance ("provider", "user", "local").
    pub async fn model(&self, account: AccountId, model: &str, source: &str) {
        let info = json!({"model_id": model, "display_name": model,
            "pricing": {"input_per_mtok": 0.0, "output_per_mtok": 0.0, "source": source}});
        sqlx::query(
            "INSERT INTO models (account_id, model_id, display_name, info, discovered_at) VALUES (?, ?, ?, ?, ?)",
        )
        .bind(account.to_string())
        .bind(model)
        .bind(model)
        .bind(info.to_string())
        .bind(ts(at("2026-01-01T00:00:00Z")))
        .execute(self.pool())
        .await
        .unwrap();
    }

    pub async fn usage(&self, u: UsageSeed) {
        sqlx::query(
            "INSERT INTO model_usage (id, at, account_id, model_id, employee_id, task_id, purpose, input_tokens,
                                      output_tokens, cost_usd, latency_ms, success, error_kind)
             VALUES (?, ?, ?, ?, ?, ?, 'work', ?, ?, ?, ?, ?, ?)",
        )
        .bind(new_id())
        .bind(ts(u.at))
        .bind(u.account.to_string())
        .bind(&u.model)
        .bind(u.employee.map(|e| e.to_string()))
        .bind(u.task.map(|t| t.to_string()))
        .bind(u.tokens.map(|t| t.0))
        .bind(u.tokens.map(|t| t.1))
        .bind(u.cost)
        .bind(u.latency_ms)
        .bind(u.error.is_none())
        .bind(&u.error)
        .execute(self.pool())
        .await
        .unwrap();
    }

    /// A row in the durable event log, as the bus persister would write it.
    pub async fn event(&self, kind: &str, when: &str, payload: Value) {
        sqlx::query("INSERT INTO events (id, kind, at, summary, payload) VALUES (?, ?, ?, ?, ?)")
            .bind(new_id())
            .bind(kind)
            .bind(ts(at(when)))
            .bind(format!("{kind} happened"))
            .bind(payload.to_string())
            .execute(self.pool())
            .await
            .unwrap();
    }

    pub async fn health_event(
        &self,
        account: AccountId,
        when: &str,
        status: &str,
        until: Option<&str>,
    ) {
        self.event(
            "account_health_changed",
            when,
            json!({"account_id": account, "status": status, "error_kind": "rate_limited",
                   "unavailable_until": until.map(|u| ts(at(u)))}),
        )
        .await;
    }

    pub async fn run(
        &self,
        employee: EmployeeId,
        task: Option<TaskId>,
        status: &str,
        created: &str,
        finished: Option<&str>,
        steps: u32,
    ) -> RunId {
        let id = RunId::new();
        sqlx::query(
            "INSERT INTO agent_runs (id, employee_id, company_id, task_id, status, objective, state, created_at, updated_at, finished_at)
             VALUES (?, ?, ?, ?, ?, 'do the work', ?, ?, ?, ?)",
        )
        .bind(id.to_string())
        .bind(employee.to_string())
        .bind(self.company.to_string())
        .bind(task.map(|t| t.to_string()))
        .bind(status)
        .bind(json!({"steps": steps, "model_switches": 1}).to_string())
        .bind(ts(at(created)))
        .bind(ts(at(finished.unwrap_or(created))))
        .bind(finished.map(|f| ts(at(f))))
        .execute(self.pool())
        .await
        .unwrap();
        id
    }

    pub async fn status_event(&self, run: RunId, employee: EmployeeId, when: &str, status: &str) {
        self.event(
            "agent_status_changed",
            when,
            json!({"run_id": run, "employee_id": employee, "company_id": self.company, "status": status}),
        )
        .await;
    }

    pub async fn tool_execution(&self, run: RunId, status: &str, when: &str) {
        sqlx::query(
            "INSERT INTO tool_executions (run_id, call_id, tool, arguments, effect, status, started_at)
             VALUES (?, ?, 'write_file', '{}', 'write', ?, ?)",
        )
        .bind(run.to_string())
        .bind(new_id())
        .bind(status)
        .bind(ts(at(when)))
        .execute(self.pool())
        .await
        .unwrap();
    }

    pub async fn tool_audit(&self, run: RunId, employee: EmployeeId, outcome: &str, when: &str) {
        sqlx::query(
            "INSERT INTO tool_audit (id, at, run_id, employee_id, company_id, tool, args_digest, summary, decision, outcome, duration_ms)
             VALUES (?, ?, ?, ?, ?, 'write_file', 'd', 's', 'allowed', ?, 250)",
        )
        .bind(new_id())
        .bind(ts(at(when)))
        .bind(run.to_string())
        .bind(employee.to_string())
        .bind(self.company.to_string())
        .bind(outcome)
        .execute(self.pool())
        .await
        .unwrap();
    }

    pub async fn handover(&self, run: RunId, employee: EmployeeId, reason_type: &str, when: &str) {
        sqlx::query("INSERT INTO handovers (id, run_id, employee_id, reason, report, at) VALUES (?, ?, ?, ?, ?, ?)")
            .bind(new_id())
            .bind(run.to_string())
            .bind(employee.to_string())
            .bind(reason_type)
            .bind(json!({"reason": {"type": reason_type, "detail": "x"}}).to_string())
            .bind(ts(at(when)))
            .execute(self.pool())
            .await
            .unwrap();
    }
}

#[derive(Clone)]
pub struct TaskSeed {
    pub title: String,
    pub status: String,
    pub priority: String,
    pub project: Option<ProjectId>,
    pub parent: Option<TaskId>,
    pub department: Option<DepartmentId>,
    pub assignee: Option<EmployeeId>,
    pub effort: Option<f64>,
    pub budget_usd: Option<f64>,
    pub kind: Option<String>,
    pub deadline: Option<DateTime<Utc>>,
    pub created: DateTime<Utc>,
    pub started: Option<DateTime<Utc>>,
    pub completed: Option<DateTime<Utc>>,
    pub status_changed: Option<DateTime<Utc>>,
    pub reason: Option<String>,
    pub milestone: Option<String>,
}

impl TaskSeed {
    pub fn new(title: &str, status: &str) -> Self {
        Self {
            title: title.to_string(),
            status: status.to_string(),
            priority: "normal".to_string(),
            project: None,
            parent: None,
            department: None,
            assignee: None,
            effort: None,
            budget_usd: None,
            kind: None,
            deadline: None,
            created: at("2026-03-01T09:00:00Z"),
            started: None,
            completed: None,
            status_changed: None,
            reason: None,
            milestone: None,
        }
    }

    pub fn project(mut self, p: ProjectId) -> Self {
        self.project = Some(p);
        self
    }

    pub fn assignee(mut self, e: EmployeeId) -> Self {
        self.assignee = Some(e);
        self
    }

    pub fn created(mut self, when: &str) -> Self {
        self.created = at(when);
        self
    }

    pub fn started(mut self, when: &str) -> Self {
        self.started = Some(at(when));
        self
    }

    pub fn completed(mut self, when: &str) -> Self {
        self.completed = Some(at(when));
        self
    }

    pub fn deadline(mut self, when: &str) -> Self {
        self.deadline = Some(at(when));
        self
    }

    pub fn effort(mut self, e: f64) -> Self {
        self.effort = Some(e);
        self
    }
}

#[derive(Clone)]
pub struct UsageSeed {
    pub at: DateTime<Utc>,
    pub account: AccountId,
    pub model: String,
    pub employee: Option<EmployeeId>,
    pub task: Option<TaskId>,
    /// (input, output)
    pub tokens: Option<(i64, i64)>,
    pub cost: Option<f64>,
    pub latency_ms: i64,
    pub error: Option<String>,
}

impl UsageSeed {
    /// A successful request with known tokens and cost.
    pub fn ok(account: AccountId, when: &str, cost: f64) -> Self {
        Self {
            at: at(when),
            account,
            model: "model-a".to_string(),
            employee: None,
            task: None,
            tokens: Some((1000, 200)),
            cost: Some(cost),
            latency_ms: 500,
            error: None,
        }
    }

    /// A successful request whose cost (pricing) is unknown.
    pub fn unpriced(account: AccountId, when: &str) -> Self {
        Self {
            cost: None,
            ..Self::ok(account, when, 0.0)
        }
    }

    /// A failed request: no tokens, no cost.
    pub fn failed(account: AccountId, when: &str, kind: &str) -> Self {
        Self {
            tokens: None,
            cost: None,
            error: Some(kind.to_string()),
            ..Self::ok(account, when, 0.0)
        }
    }

    pub fn employee(mut self, e: EmployeeId) -> Self {
        self.employee = Some(e);
        self
    }

    pub fn task(mut self, t: TaskId) -> Self {
        self.task = Some(t);
        self
    }

    pub fn model(mut self, m: &str) -> Self {
        self.model = m.to_string();
        self
    }

    pub fn latency(mut self, ms: i64) -> Self {
        self.latency_ms = ms;
        self
    }
}
