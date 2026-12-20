//! Shared fixture for the service-level tests.
#![allow(dead_code)]

use aai_core::id::{CompanyId, DepartmentId, EmployeeId, TaskId};
use aai_core::{Event, EventBus, EventKind};
use aai_storage::Db;
use aai_tasks::{
    Evidence, EvidenceKind, NewTask, Task, TaskResult, TaskService, TaskSpec, TaskStatus,
    Transition,
};
use chrono::{DateTime, Duration, SubsecRound, Utc};
use std::sync::{Arc, Mutex};
use tokio::sync::broadcast::Receiver;

pub struct Fx {
    pub db: Db,
    pub svc: TaskService,
    pub events: Receiver<Event>,
    pub company: CompanyId,
    /// Set by [`Fx::with_manual_clock`]: the time the service believes it is.
    clock: Option<Arc<Mutex<DateTime<Utc>>>>,
}

impl Fx {
    pub async fn new() -> Self {
        let db = Db::open_in_memory().await.unwrap();
        let bus = EventBus::new(4096);
        let events = bus.subscribe();
        let svc = TaskService::new(db.clone(), bus);
        let mut fx = Self {
            db,
            svc,
            events,
            company: CompanyId::new(),
            clock: None,
        };
        fx.company = fx.add_company("Acme").await;
        fx
    }

    /// A fixture on a database file, for tests that reopen it (a restart).
    pub async fn on_disk(path: &std::path::Path) -> Self {
        let db = Db::open(path).await.unwrap();
        let bus = EventBus::new(4096);
        let events = bus.subscribe();
        let svc = TaskService::new(db.clone(), bus);
        let mut fx = Self {
            db,
            svc,
            events,
            company: CompanyId::new(),
            clock: None,
        };
        fx.company = fx.add_company("Acme").await;
        fx
    }

    /// A fixture whose service runs on a clock the test moves by hand
    /// ([`Fx::advance`]), starting at the real current time.
    pub async fn with_manual_clock() -> Self {
        let db = Db::open_in_memory().await.unwrap();
        let bus = EventBus::new(4096);
        let events = bus.subscribe();
        let clock = Arc::new(Mutex::new(Utc::now().trunc_subsecs(6)));
        let source = clock.clone();
        let svc =
            TaskService::with_clock(db.clone(), bus, Arc::new(move || *source.lock().unwrap()));
        let mut fx = Self {
            db,
            svc,
            events,
            company: CompanyId::new(),
            clock: Some(clock),
        };
        fx.company = fx.add_company("Acme").await;
        fx
    }

    /// Move the manual clock forward.
    pub fn advance(&self, by: Duration) {
        let clock = self.clock.as_ref().expect("fixture has no manual clock");
        *clock.lock().unwrap() += by;
    }

    /// The manual clock's current time.
    pub fn time(&self) -> DateTime<Utc> {
        *self
            .clock
            .as_ref()
            .expect("fixture has no manual clock")
            .lock()
            .unwrap()
    }

    pub async fn add_company(&self, name: &str) -> CompanyId {
        let id = CompanyId::new();
        sqlx::query("INSERT INTO companies (id, name, created_at, updated_at) VALUES (?, ?, '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')")
            .bind(id.to_string())
            .bind(name)
            .execute(self.db.pool())
            .await
            .unwrap();
        id
    }

    pub async fn add_employee_in(&self, company: CompanyId, name: &str) -> EmployeeId {
        let id = EmployeeId::new();
        sqlx::query(
            "INSERT INTO employees (id, company_id, name, title, role_kind, status, created_at)
             VALUES (?, ?, ?, 'Engineer', 'specialist', 'active', '2026-01-01T00:00:00Z')",
        )
        .bind(id.to_string())
        .bind(company.to_string())
        .bind(name)
        .execute(self.db.pool())
        .await
        .unwrap();
        id
    }

    pub async fn add_employee(&self, name: &str) -> EmployeeId {
        self.add_employee_in(self.company, name).await
    }

    pub async fn add_department(&self, name: &str) -> DepartmentId {
        let id = DepartmentId::new();
        sqlx::query("INSERT INTO departments (id, company_id, name, created_at) VALUES (?, ?, ?, '2026-01-01T00:00:00Z')")
            .bind(id.to_string())
            .bind(self.company.to_string())
            .bind(name)
            .execute(self.db.pool())
            .await
            .unwrap();
        id
    }

    pub fn new_task(&self, title: &str) -> NewTask {
        NewTask::new(self.company, title)
    }

    /// A Backlog task with no dependencies.
    pub async fn task(&self, title: &str) -> Task {
        self.svc.create_task(self.new_task(title)).await.unwrap()
    }

    pub async fn task_depending_on(&self, title: &str, deps: &[TaskId]) -> Task {
        let mut new = self.new_task(title);
        new.dependencies = deps.to_vec();
        self.svc.create_task(new).await.unwrap()
    }

    pub async fn task_with_criteria(&self, title: &str, criteria: &[&str]) -> Task {
        let mut new = self.new_task(title);
        new.spec = TaskSpec {
            acceptance_criteria: criteria.iter().map(|c| c.to_string()).collect(),
            ..Default::default()
        };
        self.svc.create_task(new).await.unwrap()
    }

    pub async fn status(&self, id: TaskId) -> TaskStatus {
        self.svc.get_task(id).await.unwrap().status
    }

    pub async fn go(&self, id: TaskId, to: TaskStatus) -> Task {
        self.svc
            .transition(id, Transition::to(to))
            .await
            .unwrap()
            .task
    }

    /// Drive a task from wherever the readiness rule left it to InProgress, owned by `who`.
    pub async fn start(&self, id: TaskId, who: EmployeeId) -> Task {
        if self.status(id).await != TaskStatus::Ready {
            self.go(id, TaskStatus::Ready).await;
        }
        self.svc.assign(id, who).await.unwrap();
        self.go(id, TaskStatus::InProgress).await
    }

    /// Start and complete a task, supplying passing evidence for each of its criteria.
    pub async fn finish(&self, id: TaskId, who: EmployeeId) -> Task {
        self.start(id, who).await;
        let n = self
            .svc
            .get_task(id)
            .await
            .unwrap()
            .spec
            .acceptance_criteria
            .len();
        self.svc.complete(id, passing(n)).await.unwrap().task
    }

    /// Everything published since the last drain.
    pub fn drain(&mut self) -> Vec<Event> {
        let mut out = Vec::new();
        while let Ok(e) = self.events.try_recv() {
            out.push(e);
        }
        out
    }

    pub fn drain_kind(&mut self, kind: EventKind) -> Vec<Event> {
        self.drain()
            .into_iter()
            .filter(|e| e.kind == kind)
            .collect()
    }

    /// Overwrite a status behind the service's back, to simulate stale state after a crash.
    pub async fn force_status(&self, id: TaskId, status: TaskStatus) {
        sqlx::query("UPDATE tasks SET status = ?, status_reason = NULL WHERE id = ?")
            .bind(status.as_str())
            .bind(id.to_string())
            .execute(self.db.pool())
            .await
            .unwrap();
    }
}

pub fn evidence(criterion: Option<usize>, passed: bool) -> Evidence {
    Evidence {
        criterion_index: criterion,
        kind: EvidenceKind::Test,
        description: "automated check".into(),
        passed,
        verified_by: None,
        reference: Some("run-1".into()),
    }
}

/// A result with passing evidence for criteria `0..n`.
pub fn passing(n: usize) -> TaskResult {
    TaskResult {
        summary: "done".into(),
        evidence: (0..n).map(|i| evidence(Some(i), true)).collect(),
        ..Default::default()
    }
}
