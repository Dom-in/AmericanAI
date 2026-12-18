//! The background worker keeps assigned work moving.

use aai_core::CoreResult;
use aai_core::EventBus;
use aai_gateway::*;
use aai_org::{NewCompany, NewEmployee, OrgService, RoleKind};
use aai_router::Router;
use aai_runtime::{Engine, EngineConfig, NoTools, Run};
use aai_storage::Db;
use aai_tasks::{NewTask, TaskService, TaskStatus};
use aai_workforce::*;
use async_trait::async_trait;
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

struct World {
    gw: Gateway,
    tasks: TaskService,
    org: OrgService,
    worker: Worker,
    stop: Arc<AtomicBool>,
    mock: MockProvider,
    company: aai_core::id::CompanyId,
    now: Arc<Mutex<chrono::DateTime<chrono::Utc>>>,
}

async fn world(max_concurrent: usize) -> World {
    world_with(max_concurrent, None).await
}

async fn world_with(max_concurrent: usize, preparer: Option<Arc<dyn RunPreparer>>) -> World {
    let db = Db::open_in_memory().await.unwrap();
    let bus = EventBus::new(4096);
    let gw = Gateway::new(&db, Arc::new(MemorySecretStore::default()), bus.clone());
    let router = Router::new(&db, gw.clone(), bus.clone());
    let models = RoutedModels::new(&db, router).with_retry(RetryConfig {
        max_retries: 0,
        base_delay: Duration::ZERO,
        max_delay: Duration::ZERO,
        max_retry_after: Duration::ZERO,
    });
    let engine = Engine::new(
        &db,
        bus.clone(),
        Arc::new(models),
        Arc::new(NoTools),
        Arc::new(|_: &Run| None::<String>),
        EngineConfig::default(),
    );
    let tasks = TaskService::new(db.clone(), bus.clone());
    let org = OrgService::new(db.clone(), bus.clone());
    let mut dispatcher =
        Dispatcher::new(tasks.clone(), engine, Arc::new(OrgStaff::new(org.clone())));
    if let Some(p) = preparer {
        dispatcher = dispatcher.with_preparer(p);
    }
    let stop = Arc::new(AtomicBool::new(false));
    let now = Arc::new(Mutex::new(chrono::Utc::now()));
    let clock = now.clone();
    let cfg = WorkerConfig {
        max_concurrent,
        interval: Duration::from_millis(10),
        retry_initial: Duration::from_secs(30),
        retry_max: Duration::from_secs(600),
    };
    let worker = Worker::new(dispatcher, tasks.clone(), stop.clone(), cfg)
        .with_clock(Arc::new(move || *clock.lock().unwrap()));

    let mock = MockProvider::new(&["m"]);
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
    let company = org
        .create_company(NewCompany::named("Studio"))
        .await
        .unwrap()
        .id;
    World {
        gw,
        tasks,
        org,
        worker,
        stop,
        mock,
        company,
        now,
    }
}

impl World {
    async fn assigned_task(&self, title: &str) -> aai_core::id::TaskId {
        let who = self
            .org
            .hire_employee(NewEmployee::new(
                self.company,
                format!("Dev {title}"),
                "Developer",
                RoleKind::Specialist,
            ))
            .await
            .unwrap()
            .id;
        let mut new = NewTask::new(self.company, title);
        new.status = Some(TaskStatus::Ready);
        let t = self.tasks.create_task(new).await.unwrap();
        self.tasks.assign(t.id, who).await.unwrap();
        t.id
    }
    async fn status(&self, t: aai_core::id::TaskId) -> TaskStatus {
        self.tasks.get_task(t).await.unwrap().status
    }
    async fn settle(&self) {
        for _ in 0..200 {
            if self.worker.running().is_empty() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("worker did not settle");
    }
    fn advance(&self, secs: i64) {
        *self.now.lock().unwrap() += chrono::Duration::seconds(secs);
    }
}

#[tokio::test]
async fn assigned_tasks_are_picked_up_within_the_concurrency_limit() {
    let w = world(1).await;
    let a = w.assigned_task("first").await;
    let b = w.assigned_task("second").await;
    w.mock
        .push(MockStep::Text("one".into()))
        .push(MockStep::Text("two".into()));

    let p = w.worker.pass().await.unwrap();
    assert_eq!(p.started, vec![a], "oldest first, one at a time");
    assert_eq!(p.deferred, vec![b]);
    w.settle().await;
    assert_eq!(w.status(a).await, TaskStatus::Completed);

    let p = w.worker.pass().await.unwrap();
    assert_eq!(p.started, vec![b]);
    w.settle().await;
    assert_eq!(w.status(b).await, TaskStatus::Completed);
    assert!(
        w.worker.pass().await.unwrap().started.is_empty(),
        "nothing left to do"
    );
}

#[tokio::test]
async fn nothing_starts_while_the_emergency_stop_is_engaged() {
    let w = world(4).await;
    let a = w.assigned_task("first").await;
    w.stop.store(true, Ordering::SeqCst);
    let p = w.worker.pass().await.unwrap();
    assert!(p.emergency_stopped && p.started.is_empty());
    assert_eq!(w.status(a).await, TaskStatus::Assigned);
    assert!(w.mock.requests().is_empty());
}

#[tokio::test]
async fn waiting_work_is_retried_with_growing_gaps_and_resumes_when_a_model_returns() {
    let w = world(4).await;
    let a = w.assigned_task("docs").await;
    w.mock.push(MockStep::Fail(ProviderError::QuotaExhausted(
        "limit".into(),
    )));
    w.worker.pass().await.unwrap();
    w.settle().await;
    assert_eq!(w.status(a).await, TaskStatus::Waiting);

    // Not retried before its back-off elapses: the exhausted provider is left alone.
    let calls = w.mock.requests().len();
    let p = w.worker.pass().await.unwrap();
    assert_eq!(p.backing_off, vec![a]);
    assert_eq!(w.mock.requests().len(), calls);

    // The account recovers; after the back-off the same run resumes and finishes.
    let acc = w.gw.accounts().await.unwrap()[0].id;
    w.gw.reset_health(acc).await.unwrap();
    w.mock.push(MockStep::Text("Docs written.".into()));
    w.advance(31);
    let p = w.worker.pass().await.unwrap();
    assert_eq!(p.resumed, vec![a]);
    w.settle().await;
    assert_eq!(w.status(a).await, TaskStatus::Completed);
}

#[tokio::test]
async fn the_spawned_loop_runs_until_shut_down() {
    let w = world(2).await;
    let a = w.assigned_task("loop").await;
    w.mock.push(MockStep::Text("done".into()));
    let (tx, rx) = tokio::sync::watch::channel(false);
    let handle = w.worker.clone().spawn(rx);
    for _ in 0..300 {
        if w.status(a).await == TaskStatus::Completed {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(w.status(a).await, TaskStatus::Completed);
    tx.send(true).unwrap();
    tokio::time::timeout(Duration::from_secs(2), handle)
        .await
        .expect("loop stops")
        .unwrap();
}

/// Fails to prepare the first `failures` activations.
struct Flaky {
    failures: AtomicUsize,
}

#[async_trait]
impl RunPreparer for Flaky {
    async fn prepare(&self, _run: &Run) -> CoreResult<()> {
        if self.failures.load(Ordering::SeqCst) > 0 {
            self.failures.fetch_sub(1, Ordering::SeqCst);
            return Err(aai_core::CoreError::Internal(
                "the workspace disk is full".into(),
            ));
        }
        Ok(())
    }
}

#[tokio::test]
async fn a_task_whose_work_fails_to_start_is_not_left_in_progress_and_backs_off() {
    let w = world_with(
        4,
        Some(Arc::new(Flaky {
            failures: AtomicUsize::new(1),
        })),
    )
    .await;
    let a = w.assigned_task("flaky").await;
    w.mock.push(MockStep::Text("Done at last.".into()));

    assert_eq!(w.worker.pass().await.unwrap().started, vec![a]);
    w.settle().await;
    assert_eq!(
        w.status(a).await,
        TaskStatus::Assigned,
        "no worker, so not in progress"
    );
    assert!(w.worker.last_error(a).unwrap().contains("disk is full"));

    // Not retried on every pass...
    let p = w.worker.pass().await.unwrap();
    assert!(p.started.is_empty() && p.resumed.is_empty(), "{p:?}");
    assert_eq!(p.backing_off, vec![a]);
    assert!(w.mock.requests().is_empty());

    // ...but once the back-off has passed, it is picked up again as fresh work.
    w.advance(601);
    assert_eq!(w.worker.pass().await.unwrap().started, vec![a]);
    w.settle().await;
    assert_eq!(w.status(a).await, TaskStatus::Completed);
    assert!(w.worker.last_error(a).is_none());
}

#[tokio::test]
async fn a_provider_retry_after_sets_the_wait_instead_of_the_blind_back_off() {
    let w = world(4).await;
    let a = w.assigned_task("limited").await;
    w.mock.push(MockStep::Fail(ProviderError::RateLimited {
        retry_after: Some(Duration::from_secs(120)),
    }));
    w.worker.pass().await.unwrap();
    w.settle().await;
    assert_eq!(w.status(a).await, TaskStatus::Waiting);

    // The blind back-off would retry after 30s; the provider said 120s.
    w.advance(31);
    assert_eq!(w.worker.pass().await.unwrap().backing_off, vec![a]);
    w.advance(60);
    assert_eq!(w.worker.pass().await.unwrap().backing_off, vec![a]);

    let acc = w.gw.accounts().await.unwrap()[0].id;
    w.gw.reset_health(acc).await.unwrap();
    w.mock.push(MockStep::Text("Done after the limit.".into()));
    w.advance(30);
    assert_eq!(w.worker.pass().await.unwrap().resumed, vec![a]);
    w.settle().await;
    assert_eq!(w.status(a).await, TaskStatus::Completed);
}
