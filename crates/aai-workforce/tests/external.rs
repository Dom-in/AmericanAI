//! Employees staffed on an external agent CLI: the dispatcher hands their
//! task to `ExternalWork` instead of the engine, keeps the run record true to
//! what happened, and never completes the task on the CLI's say-so.

use aai_core::id::{CompanyId, EmployeeId};
use aai_core::{CoreError, CoreResult, EventBus};
use aai_gateway::*;
use aai_router::Router;
use aai_runtime::{AgentStatus, Engine, EngineConfig, NoTools, Run};
use aai_storage::Db;
use aai_tasks::{NewTask, Task, TaskService, TaskStatus};
use aai_workforce::*;
use async_trait::async_trait;
use chrono::Utc;
use serde_json::json;
use std::sync::{Arc, Mutex};

struct Staff;

#[async_trait]
impl EmployeeDirectory for Staff {
    async fn profile(&self, employee: EmployeeId) -> CoreResult<Option<WorkerProfile>> {
        Ok(Some(WorkerProfile {
            employee_id: employee,
            name: "Ada".into(),
            title: "Developer".into(),
            instructions: String::new(),
            model_policy: json!(null),
            uses_tools: true,
            needs_vision: false,
        }))
    }
}

/// Scripted external work: answers each launch from a queue.
struct Scripted {
    staffed: EmployeeId,
    answers: Mutex<Vec<CoreResult<ExternalOutcome>>>,
    wait: Mutex<LaunchWait>,
    launches: Mutex<Vec<(String, String)>>,
}

#[async_trait]
impl ExternalWork for Scripted {
    async fn staffed_on(&self, employee: EmployeeId) -> CoreResult<Option<String>> {
        Ok((employee == self.staffed).then(|| "claude-code".to_string()))
    }

    async fn work(&self, task: &Task, run: &Run, agent: &str) -> CoreResult<ExternalOutcome> {
        assert_eq!(run.status, AgentStatus::Working, "the run shows the work");
        self.launches
            .lock()
            .unwrap()
            .push((task.title.clone(), agent.to_string()));
        self.answers.lock().unwrap().remove(0)
    }

    async fn launch_wait(&self, _task: &Task) -> CoreResult<LaunchWait> {
        Ok(*self.wait.lock().unwrap())
    }
}

struct World {
    tasks: TaskService,
    dispatcher: Dispatcher,
    external: Arc<Scripted>,
    company: CompanyId,
    ada: EmployeeId,
}

async fn world(answers: Vec<CoreResult<ExternalOutcome>>) -> World {
    let db = Db::open_in_memory().await.unwrap();
    let bus = EventBus::new(1024);
    let gw = Gateway::new(&db, Arc::new(MemorySecretStore::default()), bus.clone());
    let router = Router::new(&db, gw, bus.clone());
    // No model accounts: anything sent to the engine would wait for a model.
    let engine = Engine::new(
        &db,
        bus.clone(),
        Arc::new(RoutedModels::new(&db, router)),
        Arc::new(NoTools),
        Arc::new(|_: &Run| None::<String>),
        EngineConfig::default(),
    );
    let tasks = TaskService::new(db.clone(), bus.clone());
    let (company, ada) = (CompanyId::new(), EmployeeId::new());
    let now = aai_storage::ts(aai_core::now());
    sqlx::query(
        "INSERT INTO companies (id, name, created_at, updated_at) VALUES (?, 'Studio', ?, ?)",
    )
    .bind(company.to_string())
    .bind(&now)
    .bind(&now)
    .execute(db.pool())
    .await
    .unwrap();
    sqlx::query("INSERT INTO employees (id, company_id, name, title, role_kind, status, created_at) VALUES (?, ?, 'Ada', 'Developer', 'specialist', 'available', ?)")
        .bind(ada.to_string()).bind(company.to_string()).bind(&now).execute(db.pool()).await.unwrap();
    let external = Arc::new(Scripted {
        staffed: ada,
        answers: Mutex::new(answers),
        wait: Mutex::new(LaunchWait::Unanswered),
        launches: Mutex::default(),
    });
    let dispatcher =
        Dispatcher::new(tasks.clone(), engine, Arc::new(Staff)).with_external(external.clone());
    World {
        tasks,
        dispatcher,
        external,
        company,
        ada,
    }
}

impl World {
    async fn task(&self, title: &str) -> Task {
        let mut new = NewTask::new(self.company, title);
        new.status = Some(TaskStatus::Ready);
        let t = self.tasks.create_task(new).await.unwrap();
        self.tasks.assign(t.id, self.ada).await.unwrap()
    }
}

#[tokio::test]
async fn a_finished_external_run_goes_to_review_not_done() {
    let w = world(vec![Ok(ExternalOutcome::Finished {
        summary: "<untrusted>added hello.txt</untrusted>".into(),
        success: true,
        notice: None,
    })])
    .await;
    let task = w.task("Add a greeting").await;
    let out = w.dispatcher.work_on(task.id).await.unwrap();

    assert_eq!(out.run.status, AgentStatus::Completed);
    assert_eq!(out.task.status, TaskStatus::Reviewing);
    assert!(
        out.task
            .result
            .as_ref()
            .unwrap()
            .summary
            .contains("hello.txt")
    );
    assert_eq!(
        w.external.launches.lock().unwrap().as_slice(),
        &[("Add a greeting".to_string(), "claude-code".to_string())]
    );
}

#[tokio::test]
async fn a_launch_waits_for_approval_and_continues_once_decided() {
    let w = world(vec![
        Ok(ExternalOutcome::NeedsApproval {
            reason: "first use in this company".into(),
        }),
        Ok(ExternalOutcome::Finished {
            summary: "done".into(),
            success: true,
            notice: None,
        }),
    ])
    .await;
    let task = w.task("Fix the parser").await;
    let held = w.dispatcher.work_on(task.id).await.unwrap();
    assert_eq!(held.run.status, AgentStatus::WaitingForApproval);
    assert_eq!(held.task.status, TaskStatus::Waiting);
    assert!(!w.dispatcher.approval_decided(&held.run).await.unwrap());

    // Not decided yet: nothing is launched again.
    let still = w.dispatcher.work_on(task.id).await.unwrap();
    assert_eq!(still.task.status, TaskStatus::Waiting);
    assert_eq!(w.external.launches.lock().unwrap().len(), 1);

    // No question at all is no answer: it does not go on by itself.
    *w.external.wait.lock().unwrap() = LaunchWait::NotAsked;
    assert!(!w.dispatcher.approval_decided(&held.run).await.unwrap());

    *w.external.wait.lock().unwrap() = LaunchWait::Answered;
    assert!(w.dispatcher.approval_decided(&held.run).await.unwrap());
    let done = w.dispatcher.work_on(task.id).await.unwrap();
    assert_eq!(done.run.id, held.run.id, "the same run continues");
    assert_eq!(done.task.status, TaskStatus::Reviewing);
    assert_eq!(w.external.launches.lock().unwrap().len(), 2);
}

#[tokio::test]
async fn limits_refusals_and_failures_are_recorded_honestly() {
    let resets = Utc::now() + chrono::Duration::hours(3);
    let w = world(vec![
        Ok(ExternalOutcome::Later {
            reason: "Claude subscription limit reached".into(),
            retry_at: Some(resets),
        }),
        Ok(ExternalOutcome::Stopped {
            reason: "stopped by the owner".into(),
        }),
        Ok(ExternalOutcome::Denied {
            reason: "the repository is not trusted".into(),
        }),
        Ok(ExternalOutcome::Finished {
            summary: "the agent exited with code 1".into(),
            success: false,
            notice: None,
        }),
        Err(CoreError::Internal("worktree could not be made".into())),
    ])
    .await;

    let waiting = w.task("One").await;
    let out = w.dispatcher.work_on(waiting.id).await.unwrap();
    assert_eq!(out.run.status, AgentStatus::WaitingForResources);
    assert_eq!(out.run.state.retry_at, Some(resets));
    assert_eq!(out.task.status, TaskStatus::Waiting);

    let stopped = w.task("Stopped").await;
    let out = w.dispatcher.work_on(stopped.id).await.unwrap();
    assert_eq!(out.run.status, AgentStatus::Paused);
    assert_eq!(out.task.status, TaskStatus::Waiting);
    let open = w.dispatcher.open_run(stopped.id).await.unwrap();
    assert_eq!(open.map(|r| r.id), Some(out.run.id), "it can go on");

    let refused = w.task("Two").await;
    let out = w.dispatcher.work_on(refused.id).await.unwrap();
    assert_eq!(out.run.status, AgentStatus::Blocked);
    assert_eq!(out.task.status, TaskStatus::Blocked);

    let failed = w.task("Three").await;
    let out = w.dispatcher.work_on(failed.id).await.unwrap();
    assert_eq!(out.run.status, AgentStatus::Failed);
    assert_eq!(out.task.status, TaskStatus::Failed);

    // A launch that could not be made: the task goes back, not left in progress.
    let broken = w.task("Four").await;
    assert!(w.dispatcher.work_on(broken.id).await.is_err());
    let after = w.tasks.get_task(broken.id).await.unwrap();
    assert_eq!(after.status, TaskStatus::Assigned);
    assert!(w.dispatcher.open_run(broken.id).await.unwrap().is_none());
}
