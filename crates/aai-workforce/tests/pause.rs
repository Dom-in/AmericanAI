//! Owner pauses hold an employee's work in the worker, and lifting them lets
//! the same work continue where it stopped.
//!
//! Which scopes cover whom (department trees, stacking) is `aai-org`'s and
//! tested there; here a [`Switchboard`] stands in for `OrgService::is_paused`
//! with real `PauseReason` values, and the real service answers "not paused".

use aai_core::id::{CompanyId, EmployeeId, TaskId};
use aai_core::{CoreError, CoreResult, EventBus};
use aai_gateway::*;
use aai_org::{
    ActingHuman, NewCompany, NewEmployee, OrgService, PauseReason, PauseScope, RoleKind,
};
use aai_router::Router;
use aai_runtime::{AgentStatus, Engine, EngineConfig, NoTools, RunControl};
use aai_storage::Db;
use aai_tasks::{NewTask, TaskService, TaskStatus};
use aai_workforce::*;
use async_trait::async_trait;
use std::collections::HashMap;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::Duration;

struct World {
    tasks: TaskService,
    org: OrgService,
    dispatcher: Dispatcher,
    worker: Worker,
    board: PauseBoard,
    mock: MockProvider,
    company: CompanyId,
    pauses: Switchboard,
}

/// Active pauses per employee, as `OrgService::is_paused` would report them.
#[derive(Clone, Default)]
struct Switchboard(Arc<Mutex<HashMap<EmployeeId, PauseReason>>>);

impl Switchboard {
    fn pause(&self, who: EmployeeId, scope: PauseScope, reason: &str) -> PauseReason {
        let why = PauseReason {
            pause_id: format!("p-{who}"),
            scope,
            reason: reason.into(),
            since: chrono::Utc::now(),
            by: ActingHuman {
                user_id: "owner".into(),
                session_id: "s1".into(),
            },
        };
        self.0.lock().unwrap().insert(who, why.clone());
        why
    }
    fn resume(&self, who: EmployeeId) {
        self.0.lock().unwrap().remove(&who);
    }
}

#[async_trait]
impl PauseCheck for Switchboard {
    async fn is_paused(&self, who: EmployeeId) -> CoreResult<Option<PauseReason>> {
        Ok(self.0.lock().unwrap().get(&who).cloned())
    }
}

/// A pause check that always fails, to prove the worker fails closed.
struct Broken;

#[async_trait]
impl PauseCheck for Broken {
    async fn is_paused(&self, _: EmployeeId) -> CoreResult<Option<PauseReason>> {
        Err(CoreError::Internal("database is locked".into()))
    }
}

enum Check {
    /// The test's switchboard.
    Switch,
    /// The real organisation service (nothing paused).
    Org,
    Broken,
}

/// Holds each activation for a moment before the engine takes over, so a
/// pass can run while the work is under way.
struct SlowStart;

#[async_trait]
impl RunPreparer for SlowStart {
    async fn prepare(&self, _: &aai_runtime::Run) -> CoreResult<()> {
        tokio::time::sleep(Duration::from_millis(300)).await;
        Ok(())
    }
}

async fn world(kind: Check) -> World {
    world_with(kind, None).await
}

async fn world_with(kind: Check, preparer: Option<Arc<dyn RunPreparer>>) -> World {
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
    let board = PauseBoard::new();
    let stop = Arc::new(AtomicBool::new(false));
    let inner: Arc<dyn RunControl> = Arc::new(|_: &aai_runtime::Run| None::<String>);
    let engine = Engine::new(
        &db,
        bus.clone(),
        Arc::new(models),
        Arc::new(NoTools),
        board.control_after(inner),
        EngineConfig::default(),
    );
    let tasks = TaskService::new(db.clone(), bus.clone());
    let org = OrgService::new(db.clone(), bus.clone());
    let mut dispatcher =
        Dispatcher::new(tasks.clone(), engine, Arc::new(OrgStaff::new(org.clone())));
    if let Some(p) = preparer {
        dispatcher = dispatcher.with_preparer(p);
    }
    let pauses = Switchboard::default();
    let check: Arc<dyn PauseCheck> = match kind {
        Check::Switch => Arc::new(pauses.clone()),
        Check::Org => Arc::new(org.clone()),
        Check::Broken => Arc::new(Broken),
    };
    let worker = Worker::new(
        dispatcher.clone(),
        tasks.clone(),
        stop,
        WorkerConfig {
            max_concurrent: 4,
            interval: Duration::from_millis(10),
            ..WorkerConfig::default()
        },
    )
    .with_pauses(check, board.clone());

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
        tasks,
        org,
        dispatcher,
        worker,
        board,
        mock,
        company,
        pauses,
    }
}

impl World {
    async fn hire(&self) -> EmployeeId {
        let new = NewEmployee::new(self.company, "Ada", "Developer", RoleKind::Specialist);
        self.org.hire_employee(new).await.unwrap().id
    }

    async fn task_for(&self, who: EmployeeId) -> TaskId {
        let mut new = NewTask::new(self.company, "Write the docs");
        new.status = Some(TaskStatus::Ready);
        let t = self.tasks.create_task(new).await.unwrap();
        self.tasks.assign(t.id, who).await.unwrap();
        t.id
    }

    async fn status(&self, t: TaskId) -> TaskStatus {
        self.tasks.get_task(t).await.unwrap().status
    }

    async fn settle(&self) {
        for _ in 0..300 {
            if self.worker.running().is_empty() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("worker did not settle");
    }
}

fn held(p: &PassReport) -> Vec<TaskId> {
    p.paused.iter().map(|(t, _)| *t).collect()
}

#[tokio::test]
async fn unpaused_employees_work_as_usual_with_the_real_pause_check() {
    let w = world(Check::Org).await;
    let ada = w.hire().await;
    let task = w.task_for(ada).await;
    w.mock.push(MockStep::Text("Docs written.".into()));
    let p = w.worker.pass().await.unwrap();
    assert_eq!(p.started, vec![task]);
    assert!(p.paused.is_empty());
    w.settle().await;
    assert_eq!(w.status(task).await, TaskStatus::Completed);
}

#[tokio::test]
async fn a_pause_holds_the_task_untouched_and_resume_picks_it_up() {
    let w = world(Check::Switch).await;
    let ada = w.hire().await;
    let bo = w.hire().await;
    let task = w.task_for(ada).await;
    let other = w.task_for(bo).await;
    w.pauses
        .pause(ada, PauseScope::Employee(ada), "reviewing her output");

    w.mock.push(MockStep::Text("done".into()));
    let p = w.worker.pass().await.unwrap();
    assert_eq!(p.started, vec![other], "others keep working");
    assert_eq!(held(&p), vec![task]);
    match &p.paused[0].1 {
        PauseHold::Paused(why) => {
            assert_eq!(why.scope, PauseScope::Employee(ada));
            assert_eq!(why.reason, "reviewing her output");
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(
        p.paused[0].1.describe(),
        "employee paused by the owner: reviewing her output"
    );
    assert!(p.deferred.is_empty() && p.backing_off.is_empty());
    w.settle().await;
    assert_eq!(
        w.status(task).await,
        TaskStatus::Assigned,
        "task left as it is"
    );
    assert_eq!(w.mock.requests().len(), 1, "only Bo's model was woken");
    assert!(w.board.held(ada).is_some());

    w.pauses.resume(ada);
    w.mock.push(MockStep::Text("Docs written.".into()));
    let p = w.worker.pass().await.unwrap();
    assert_eq!(p.started, vec![task]);
    assert!(p.paused.is_empty());
    assert!(w.board.held(ada).is_none());
    w.settle().await;
    assert_eq!(w.status(task).await, TaskStatus::Completed);
}

#[tokio::test]
async fn a_department_or_company_pause_is_reported_with_its_scope() {
    let w = world(Check::Switch).await;
    let ada = w.hire().await;
    let task = w.task_for(ada).await;
    w.pauses
        .pause(ada, PauseScope::Company(w.company), "end of quarter");
    let p = w.worker.pass().await.unwrap();
    assert_eq!(held(&p), vec![task]);
    assert_eq!(
        p.paused[0].1.describe(),
        "company paused by the owner: end of quarter"
    );
    assert!(w.mock.requests().is_empty());
}

#[tokio::test]
async fn a_failing_pause_check_holds_the_work() {
    let w = world(Check::Broken).await;
    let ada = w.hire().await;
    let task = w.task_for(ada).await;
    let p = w.worker.pass().await.unwrap();
    assert!(p.started.is_empty());
    assert_eq!(held(&p), vec![task]);
    assert!(
        matches!(&p.paused[0].1, PauseHold::CheckFailed(e) if e.contains("database is locked"))
    );
    assert_eq!(w.status(task).await, TaskStatus::Assigned);
    assert!(w.mock.requests().is_empty());
    assert!(
        w.board.held(ada).is_some(),
        "the engine is told to hold her too"
    );
}

#[tokio::test]
async fn a_run_parked_by_a_pause_keeps_its_checkpoint_and_resumes_when_lifted() {
    let w = world(Check::Switch).await;
    let ada = w.hire().await;
    let task = w.task_for(ada).await;
    let reason = w
        .pauses
        .pause(ada, PauseScope::Employee(ada), "budget review");
    // The board says she is held (as a pass would after the pause): work that
    // was already under way is parked at the next step boundary.
    w.board.record(ada, Some(&PauseHold::Paused(reason)));
    let out = w.dispatcher.work_on(task).await.unwrap();
    assert_eq!(out.run.status, AgentStatus::Paused);
    assert!(
        parked_by_pause(&out.run),
        "{:?}",
        out.run.state.status_reason
    );
    assert!(
        out.run
            .state
            .status_reason
            .as_deref()
            .unwrap()
            .contains("budget review")
    );
    assert_eq!(out.task.status, TaskStatus::Waiting);
    assert!(w.mock.requests().is_empty());

    // Still paused: held, not resumed.
    let p = w.worker.pass().await.unwrap();
    assert_eq!(held(&p), vec![task]);
    assert!(p.resumed.is_empty());

    // Lifted: the same run continues and finishes.
    w.pauses.resume(ada);
    w.mock.push(MockStep::Text("Docs written.".into()));
    let p = w.worker.pass().await.unwrap();
    assert_eq!(p.resumed, vec![task]);
    w.settle().await;
    assert_eq!(w.status(task).await, TaskStatus::Completed);
    let runs = w
        .dispatcher
        .engine()
        .store()
        .list_for_task(task)
        .await
        .unwrap();
    assert_eq!(runs.len(), 1, "the parked run was resumed, not replaced");
}

#[tokio::test]
async fn running_work_is_parked_once_its_employee_is_paused() {
    let w = world_with(Check::Switch, Some(Arc::new(SlowStart))).await;
    let ada = w.hire().await;
    let task = w.task_for(ada).await;
    let p = w.worker.pass().await.unwrap();
    assert_eq!(p.started, vec![task]);
    // Paused while her work is under way; the next pass tells the engine.
    w.pauses
        .pause(ada, PauseScope::Employee(ada), "stop for now");
    let p = w.worker.pass().await.unwrap();
    assert!(p.started.is_empty() && p.resumed.is_empty());
    assert!(w.board.held(ada).is_some());
    w.settle().await;
    let run = w
        .dispatcher
        .open_run(task)
        .await
        .unwrap()
        .expect("the run is kept");
    assert!(parked_by_pause(&run), "{:?}", run.state.status_reason);
    assert_eq!(w.status(task).await, TaskStatus::Waiting);
    assert!(w.mock.requests().is_empty(), "parked before any model call");

    w.pauses.resume(ada);
    w.mock.push(MockStep::Text("done".into()));
    assert_eq!(w.worker.pass().await.unwrap().resumed, vec![task]);
    w.settle().await;
    assert_eq!(w.status(task).await, TaskStatus::Completed);
}

#[tokio::test]
async fn the_engine_control_puts_the_emergency_stop_and_a_persons_stop_first() {
    let w = world(Check::Switch).await;
    let ada = w.hire().await;
    let task = w.task_for(ada).await;
    w.mock.push(MockStep::Text("done".into()));
    let run = w.dispatcher.work_on(task).await.unwrap().run;
    assert!(!parked_by_pause(&run), "a completed run is not parked");

    let reason = w.pauses.pause(ada, PauseScope::Employee(ada), "audit");
    let board = PauseBoard::new();
    board.record(ada, Some(&PauseHold::Paused(reason)));
    let stop: Arc<dyn RunControl> =
        Arc::new(|_: &aai_runtime::Run| Some("emergency stop is engaged".to_string()));
    let none: Arc<dyn RunControl> = Arc::new(|_: &aai_runtime::Run| None::<String>);
    // A stop's own reason wins, so its runs are not resumed as "parked by a pause".
    assert_eq!(
        board.control_after(stop).should_pause(&run).as_deref(),
        Some("emergency stop is engaged")
    );
    let held = board
        .control_after(none.clone())
        .should_pause(&run)
        .unwrap();
    assert!(
        held.starts_with(ORG_PAUSE_PREFIX) && held.ends_with("audit"),
        "{held}"
    );
    board.record(ada, None);
    assert!(board.control_after(none).should_pause(&run).is_none());
}
