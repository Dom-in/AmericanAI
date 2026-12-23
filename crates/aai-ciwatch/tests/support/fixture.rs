//! A database with a company, an employee, a connected repository and an
//! open agent PR in `git_trace`, plus recording fakes for the seams.

use super::{Fake, TOKEN, fake_forgejo, fake_github};
use aai_ciwatch::*;
use aai_core::EventBus;
use aai_core::id::{CompanyId, EmployeeId};
use aai_git::pr::{BranchLink, TracePrState};
use aai_git::{ConnectedRepo, RepoRef, RepoStore, RepositoryId, TraceStore};
use aai_storage::Db;
use aai_tasks::TaskService;
use async_trait::async_trait;
use chrono::{DateTime, Duration, Utc};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

pub const PR: u64 = 42;

#[derive(Default)]
pub struct Gate {
    pub stop: AtomicBool,
    pub paused: AtomicBool,
}

#[async_trait]
impl WorkGate for Gate {
    fn emergency_stopped(&self) -> bool {
        self.stop.load(Ordering::SeqCst)
    }
    async fn employee_paused(&self, _e: EmployeeId) -> CiResult<bool> {
        Ok(self.paused.load(Ordering::SeqCst))
    }
}

#[derive(Default)]
pub struct Alerts(pub Mutex<Vec<OwnerAlert>>, pub Mutex<Vec<CommentAlert>>);

#[async_trait]
impl OwnerNotifier for Alerts {
    async fn attempts_exhausted(&self, alert: &OwnerAlert) -> CiResult<()> {
        self.0.lock().unwrap().push(alert.clone());
        Ok(())
    }
    async fn comment_tasks_exhausted(&self, alert: &CommentAlert) -> CiResult<()> {
        self.1.lock().unwrap().push(alert.clone());
        Ok(())
    }
}

pub struct AllSelected;

#[async_trait]
impl RepoSelection for AllSelected {
    async fn selected(&self, _r: RepositoryId) -> CiResult<bool> {
        Ok(true)
    }
}

pub struct Loopback(pub String);

#[async_trait]
impl ClientFactory for Loopback {
    async fn client_for(&self, _r: RepositoryId) -> CiResult<(RepoRef, Arc<dyn GitHubApi>)> {
        Ok((
            RepoRef::new("acme", "widgets"),
            Arc::new(RestGitHub::new(&self.0, TOKEN)?.with_max_log_download(256 * 1024)),
        ))
    }
}

/// A Forgejo repository: GitHub's questions are refused, the watch gets a
/// Forgejo client.
pub struct LoopbackForgejo(pub String);

#[async_trait]
impl ClientFactory for LoopbackForgejo {
    async fn client_for(&self, _r: RepositoryId) -> CiResult<(RepoRef, Arc<dyn GitHubApi>)> {
        Err(CiError::invalid("acme/widgets is not on GitHub"))
    }
    async fn watch_client_for(&self, _r: RepositoryId) -> CiResult<(RepoRef, Arc<dyn GitHubApi>)> {
        Ok((
            RepoRef::new("acme", "widgets"),
            Arc::new(RestGitHub::forgejo(&self.0, TOKEN)?),
        ))
    }
}

pub struct Fx {
    pub db: Db,
    pub fake: Fake,
    pub tasks: TaskService,
    pub watcher: CiWatcher,
    pub gate: Arc<Gate>,
    pub alerts: Arc<Alerts>,
    pub repo: RepositoryId,
    pub employee: EmployeeId,
    pub now: DateTime<Utc>,
}

impl Fx {
    pub async fn new() -> Self {
        let fake = fake_github().await;
        let clients = Arc::new(Loopback(fake.base()));
        Self::with(fake, clients).await
    }

    /// The same, on a loopback Forgejo server.
    pub async fn forgejo() -> Self {
        let fake = fake_forgejo().await;
        let clients = Arc::new(LoopbackForgejo(fake.base()));
        Self::with(fake, clients).await
    }

    async fn with(fake: Fake, clients: Arc<dyn ClientFactory>) -> Self {
        let db = Db::open_in_memory().await.unwrap();
        let pool = db.pool().clone();
        let company = CompanyId::new();
        sqlx::query("INSERT INTO companies (id, name, created_at, updated_at) VALUES (?, 'Acme', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')")
            .bind(company.to_string()).execute(&pool).await.unwrap();
        let employee = EmployeeId::new();
        sqlx::query("INSERT INTO employees (id, company_id, name, title, role_kind, status, created_at) VALUES (?, ?, 'Ada', 'Engineer', 'specialist', 'active', '2026-01-01T00:00:00Z')")
            .bind(employee.to_string()).bind(company.to_string()).execute(&pool).await.unwrap();
        let now = Utc::now();
        let repo = RepositoryId::new();
        RepoStore::new(pool.clone())
            .insert(&ConnectedRepo {
                id: repo,
                account_id: None,
                company_id: None,
                project_id: None,
                owner: "acme".into(),
                name: "widgets".into(),
                default_branch: "dev".into(),
                local_path: None,
                pr_mode: Default::default(),
                merge_strategy: Default::default(),
                policy: Default::default(),
                templates: Default::default(),
                created_at: now,
                updated_at: now,
            })
            .await
            .unwrap();
        let trace = TraceStore::new(pool.clone());
        let link = BranchLink {
            employee_id: Some(employee),
            ..BranchLink::default()
        };
        trace.link_branch(repo, "agent/x", &link).await.unwrap();
        trace
            .set_pull_request(repo, "agent/x", Some(PR), None, TracePrState::Open)
            .await
            .unwrap();

        let tasks = TaskService::new(db.clone(), EventBus::new(64));
        let gate = Arc::new(Gate::default());
        let alerts = Arc::new(Alerts::default());
        let watcher = CiWatcher::new(
            pool.clone(),
            clients,
            Arc::new(TaskServiceSink::new(tasks.clone(), pool)),
            alerts.clone(),
            gate.clone(),
            Arc::new(AllSelected),
        )
        .with_config(WatchConfig {
            log_tail_per_job: 16 * 1024,
            excerpt_per_step: 4 * 1024,
            total_excerpt_cap: 6 * 1024,
            ..WatchConfig::default()
        });
        watcher
            .set_settings(
                repo,
                WatchSettings {
                    enabled: true,
                    max_fix_attempts: 3,
                },
                now,
            )
            .await
            .unwrap();
        Self {
            db,
            fake,
            tasks,
            watcher,
            gate,
            alerts,
            repo,
            employee,
            now,
        }
    }

    /// Tick at a time after every PR's next check.
    pub async fn tick(&mut self) -> TickReport {
        self.now += Duration::hours(2);
        self.watcher.tick(self.now).await.unwrap()
    }

    pub async fn outcome(&mut self) -> PrOutcome {
        let report = self.tick().await;
        assert_eq!(report.prs.len(), 1, "{report:?}");
        report.prs[0].2.clone().expect("poll failed")
    }

    pub async fn task_count(&self) -> i64 {
        sqlx::query_scalar("SELECT COUNT(*) FROM tasks")
            .fetch_one(self.db.pool())
            .await
            .unwrap()
    }
}
