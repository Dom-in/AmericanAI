//! Task -> run -> task: an employee takes a task, works it on routed models,
//! and the task record reflects what really happened.

use aai_core::id::{CompanyId, EmployeeId};
use aai_core::{CoreResult, EventBus, EventKind};
use aai_gateway::*;
use aai_router::Router;
use aai_runtime::{AgentStatus, Engine, EngineConfig, NoTools, Run};
use aai_storage::Db;
use aai_tasks::{Evidence, EvidenceKind, NewTask, TaskResult, TaskService, TaskStatus};
use aai_workforce::*;
use async_trait::async_trait;
use serde_json::json;
use std::sync::Arc;
use std::time::Duration;

struct Staff;

#[async_trait]
impl EmployeeDirectory for Staff {
    async fn profile(&self, employee: EmployeeId) -> CoreResult<Option<WorkerProfile>> {
        Ok(Some(WorkerProfile {
            employee_id: employee,
            name: "Ada".into(),
            title: "Rust Developer".into(),
            instructions: "Write tests first.".into(),
            model_policy: json!(null),
            uses_tools: true,
            needs_vision: false,
        }))
    }
}

struct World {
    db: Db,
    gw: Gateway,
    tasks: TaskService,
    dispatcher: Dispatcher,
    bus: EventBus,
    company: CompanyId,
    ada: EmployeeId,
}

async fn world() -> World {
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
    sqlx::query("INSERT INTO employees (id, company_id, name, title, role_kind, status, created_at) VALUES (?, ?, 'Ada', 'Rust Developer', 'specialist', 'available', ?)")
        .bind(ada.to_string()).bind(company.to_string()).bind(&now).execute(db.pool()).await.unwrap();

    let dispatcher = Dispatcher::new(tasks.clone(), engine, Arc::new(Staff));
    World {
        db,
        gw,
        tasks,
        dispatcher,
        bus,
        company,
        ada,
    }
}

impl World {
    async fn account(&self, name: &str, priority: i64, model: &str) -> MockProvider {
        let mock = MockProvider::new(&[model]);
        let acc = self
            .gw
            .add_account(NewAccount {
                provider: ProviderKind::Mock,
                display_name: name.into(),
                base_url: None,
                api_key: None,
                account_group: None,
                priority: Some(priority),
                monthly_limit_usd: None,
            })
            .await
            .unwrap();
        self.gw.install_provider(acc.id, Arc::new(mock.clone()));
        self.gw.discover_models(acc.id).await.unwrap();
        mock
    }

    async fn task(&self, title: &str, criteria: &[&str]) -> aai_tasks::Task {
        let mut new = NewTask::new(self.company, title);
        new.description = "Implement it in the parser crate.".into();
        new.status = Some(TaskStatus::Ready);
        new.spec.acceptance_criteria = criteria.iter().map(|c| c.to_string()).collect();
        new.spec.kind = Some("rust_development".into());
        let t = self.tasks.create_task(new).await.unwrap();
        self.tasks.assign(t.id, self.ada).await.unwrap()
    }
}

fn tool_call(name: &str, args: serde_json::Value) -> MockStep {
    MockStep::Respond(ChatResponse {
        model: "m".into(),
        message: Message {
            role: Role::Assistant,
            content: vec![ContentPart::ToolCall {
                id: "c1".into(),
                name: name.into(),
                arguments: args,
            }],
        },
        stop_reason: StopReason::ToolUse,
        usage: Usage {
            input_tokens: Some(10),
            output_tokens: Some(5),
            ..Default::default()
        },
    })
}

#[tokio::test]
async fn a_task_survives_a_provider_limit_and_lands_in_review_not_complete() {
    let w = world().await;
    let claude = w.account("Claude", 1, "claude").await;
    let gemini = w.account("Gemini", 2, "gemini").await;
    claude
        .push(tool_call(
            "record_progress",
            json!({"completed": ["Wrote the tokenizer"], "next_action": "Add error recovery"}),
        ))
        .push(MockStep::Fail(ProviderError::QuotaExhausted(
            "usage limit reached".into(),
        )));
    gemini.push(MockStep::Text(
        "Tokenizer and error recovery implemented.".into(),
    ));
    let mut events = w.bus.subscribe();

    let task = w
        .task(
            "Build the tokenizer",
            &["Unit tests pass", "Handles unterminated strings"],
        )
        .await;
    let out = w.dispatcher.work_on(task.id).await.unwrap();

    assert_eq!(out.run.status, AgentStatus::Completed);
    assert_eq!(out.model_switches, 1);
    assert_eq!(
        out.task.status,
        TaskStatus::Reviewing,
        "an agent's claim is not evidence: criteria still need verifying"
    );
    assert_eq!(
        out.task.result.as_ref().unwrap().summary,
        "Tokenizer and error recovery implemented."
    );

    // The agent was told the task as written, including its acceptance criteria.
    let sys = claude.requests()[0].system.clone().unwrap();
    assert!(
        sys.contains("Build the tokenizer")
            && sys.contains("1. Unit tests pass")
            && sys.contains("Write tests first.")
    );
    // The replacement picked up with the progress the first model recorded.
    assert!(
        gemini.requests()[0]
            .system
            .as_ref()
            .unwrap()
            .contains("Wrote the tokenizer")
    );

    // The task engine still refuses completion without evidence...
    assert!(
        w.tasks
            .complete(task.id, out.task.result.clone().unwrap())
            .await
            .is_err()
    );
    // ...and accepts it once every criterion has passing evidence.
    let mut result = out.task.result.clone().unwrap();
    for i in 0..2 {
        result.evidence.push(Evidence {
            criterion_index: Some(i),
            kind: EvidenceKind::Test,
            description: "cargo test".into(),
            passed: true,
            verified_by: None,
            reference: None,
        });
    }
    assert_eq!(
        w.tasks.complete(task.id, result).await.unwrap().task.status,
        TaskStatus::Completed
    );

    // Every step is on the event bus with the task id, ready for the task timeline.
    let mut kinds = vec![];
    while let Ok(e) = events.try_recv() {
        if e.payload["task_id"] == json!(task.id) {
            kinds.push(e.kind);
        }
    }
    for k in [
        EventKind::TaskStatusChanged,
        EventKind::AgentStarted,
        EventKind::AgentHandover,
        EventKind::AgentModelSwitched,
        EventKind::AgentCompleted,
    ] {
        assert!(kinds.contains(&k), "missing {k:?} in {kinds:?}");
    }
}

#[tokio::test]
async fn a_task_without_criteria_completes_when_the_agent_finishes() {
    let w = world().await;
    w.account("Claude", 1, "claude")
        .await
        .push(MockStep::Text("Renamed the module.".into()));
    let task = w.task("Rename the module", &[]).await;
    let out = w.dispatcher.work_on(task.id).await.unwrap();
    assert_eq!(out.task.status, TaskStatus::Completed);
    assert!(out.task.completed_at.is_some());
}

#[tokio::test]
async fn a_blocked_agent_blocks_its_task_with_the_reason() {
    let w = world().await;
    w.account("Claude", 1, "claude").await.push(tool_call(
        "report_blocker",
        json!({"reason": "The spec does not define escape sequences"}),
    ));
    let task = w.task("Parse string literals", &["Escapes handled"]).await;
    let out = w.dispatcher.work_on(task.id).await.unwrap();
    assert_eq!(out.task.status, TaskStatus::Blocked);
    assert!(
        out.task
            .status_reason
            .unwrap()
            .message
            .contains("escape sequences")
    );
}

#[tokio::test]
async fn task_waits_while_no_model_is_available_and_the_same_run_resumes() {
    let w = world().await;
    let claude = w.account("Claude", 1, "claude").await;
    claude.push(MockStep::Fail(ProviderError::QuotaExhausted(
        "limit".into(),
    )));
    let task = w.task("Write the docs", &[]).await;

    let out = w.dispatcher.work_on(task.id).await.unwrap();
    assert_eq!(out.run.status, AgentStatus::WaitingForResources);
    assert_eq!(out.task.status, TaskStatus::Waiting);
    assert!(
        out.task
            .status_reason
            .unwrap()
            .message
            .starts_with("Waiting for an available model")
    );
    let first_run = out.run.id;

    let acc = w.gw.accounts().await.unwrap()[0].id;
    w.gw.reset_health(acc).await.unwrap();
    claude.push(MockStep::Text("Docs written.".into()));
    let out = w.dispatcher.work_on(task.id).await.unwrap();
    assert!(out.resumed);
    assert_eq!(
        out.run.id, first_run,
        "the existing run continues; no second run is created for the task"
    );
    assert_eq!(out.task.status, TaskStatus::Completed);
    let (runs,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM agent_runs WHERE task_id = ?")
        .bind(task.id.to_string())
        .fetch_one(w.db.pool())
        .await
        .unwrap();
    assert_eq!(runs, 1);
}

#[tokio::test]
async fn unassigned_and_finished_tasks_are_refused() {
    let w = world().await;
    w.account("Claude", 1, "claude").await;
    let mut new = NewTask::new(w.company, "Unowned");
    new.status = Some(TaskStatus::Ready);
    let unowned = w.tasks.create_task(new).await.unwrap();
    assert!(w.dispatcher.work_on(unowned.id).await.is_err());

    let done = w.task("Quick fix", &[]).await;
    w.dispatcher.work_on(done.id).await.unwrap();
    assert!(
        w.dispatcher.work_on(done.id).await.is_err(),
        "completed work is not started again"
    );
    let _ = TaskResult::default();
}

// ---- a task is in progress only while its run is really being driven ---------

/// Fails every preparation, as when the workspace cannot be created.
struct BrokenWorkspace {
    finished: std::sync::atomic::AtomicUsize,
}

#[async_trait]
impl RunPreparer for BrokenWorkspace {
    async fn prepare(&self, _run: &Run) -> CoreResult<()> {
        Err(aai_core::CoreError::Internal(
            "cannot create workspace: access denied".into(),
        ))
    }
    async fn finished(&self, _run: &Run) {
        self.finished
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }
}

/// Prepares fine, then damages the run so that the engine fails to load it.
struct Sabotage {
    db: Db,
    finished: std::sync::atomic::AtomicUsize,
}

#[async_trait]
impl RunPreparer for Sabotage {
    async fn prepare(&self, run: &Run) -> CoreResult<()> {
        sqlx::query("UPDATE agent_runs SET state='damaged' WHERE id=?")
            .bind(run.id.to_string())
            .execute(self.db.pool())
            .await
            .unwrap();
        Ok(())
    }
    async fn finished(&self, _run: &Run) {
        self.finished
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }
}

#[tokio::test]
async fn a_task_is_not_put_in_progress_when_its_run_cannot_be_prepared() {
    let w = world().await;
    let claude = w.account("Claude", 1, "claude").await;
    let task = w.task("Fix the lexer", &[]).await;
    let broken = Arc::new(BrokenWorkspace {
        finished: Default::default(),
    });
    let dispatcher = w.dispatcher.clone().with_preparer(broken.clone());

    let e = dispatcher.work_on(task.id).await.unwrap_err();
    assert!(e.to_string().contains("access denied"), "{e}");
    assert_eq!(
        w.tasks.get_task(task.id).await.unwrap().status,
        TaskStatus::Assigned,
        "nobody is working on it"
    );
    assert!(claude.requests().is_empty());

    // Once the problem is gone, the same run is used and the work completes.
    claude.push(MockStep::Text("Fixed.".into()));
    let out = w.dispatcher.work_on(task.id).await.unwrap();
    assert!(out.resumed);
    assert_eq!(out.task.status, TaskStatus::Completed);
}

#[tokio::test]
async fn a_run_that_fails_to_execute_takes_its_task_out_of_in_progress() {
    let w = world().await;
    w.account("Claude", 1, "claude").await;
    let sabotage = Arc::new(Sabotage {
        db: w.db.clone(),
        finished: Default::default(),
    });
    let dispatcher = w.dispatcher.clone().with_preparer(sabotage.clone());

    // From Assigned: back to Assigned, with the error as the reason.
    let task = w.task("Fix the parser", &[]).await;
    assert!(dispatcher.work_on(task.id).await.is_err());
    let t = w.tasks.get_task(task.id).await.unwrap();
    assert_eq!(t.status, TaskStatus::Assigned);
    assert!(
        t.status_reason
            .unwrap()
            .message
            .starts_with("Work did not continue")
    );
    assert_eq!(
        sabotage.finished.load(std::sync::atomic::Ordering::SeqCst),
        1,
        "the preparer is told the activation ended"
    );

    // Found in progress (e.g. after a restart): it goes to Assigned, not left in progress.
    let other = w.task("Fix the printer", &[]).await;
    w.tasks
        .transition(other.id, aai_tasks::Transition::to(TaskStatus::InProgress))
        .await
        .unwrap();
    assert!(dispatcher.work_on(other.id).await.is_err());
    assert_eq!(
        w.tasks.get_task(other.id).await.unwrap().status,
        TaskStatus::Assigned
    );
}
