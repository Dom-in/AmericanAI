//! Tool calls already running are cancelled by the emergency stop and by
//! stopping their run, through the token `RegistryTools` gives every call.

use aai_core::id::{RunId, TaskId};
use aai_core::{EventBus, RiskLevel};
use aai_gateway::*;
use aai_org::{NewCompany, NewEmployee, OrgService, RoleKind};
use aai_router::Router;
use aai_runtime::{AgentStatus, Engine, EngineConfig, ExecutionStatus, Run};
use aai_storage::Db;
use aai_tools::{
    AuditOutcome, BuiltinConfig, Effect, ExecEnvironment, ProgramRule, ResourceLimits, ShellPolicy,
    Tool, ToolContext, ToolDescriptor, ToolError, ToolRegistry, register_builtins,
};
use aai_workforce::*;
use async_trait::async_trait;
use serde_json::{Value, json};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// Runs for up to two minutes unless it is cancelled. Records that it
/// started, and whether its future was dropped before it finished.
struct Slow {
    descriptor: ToolDescriptor,
    started: Arc<tokio::sync::Notify>,
    dropped_early: Arc<AtomicBool>,
}

struct DropFlag(Arc<AtomicBool>, bool);
impl Drop for DropFlag {
    fn drop(&mut self) {
        if !self.1 {
            self.0.store(true, Ordering::SeqCst);
        }
    }
}

#[async_trait]
impl Tool for Slow {
    fn descriptor(&self) -> &ToolDescriptor {
        &self.descriptor
    }
    async fn execute(
        &self,
        _ctx: &ToolContext,
        _args: Value,
    ) -> Result<aai_tools::ToolOutput, ToolError> {
        let mut flag = DropFlag(self.dropped_early.clone(), false);
        self.started.notify_one();
        tokio::time::sleep(Duration::from_secs(120)).await;
        flag.1 = true;
        Ok(aai_tools::ToolOutput::text("finished"))
    }
}

struct World {
    tasks: aai_tasks::TaskService,
    org: OrgService,
    dispatcher: Dispatcher,
    registry: Arc<ToolRegistry>,
    cancellation: RunCancellation,
    stopped: Arc<AtomicBool>,
    mock: MockProvider,
    company: aai_core::id::CompanyId,
    dir: tempfile::TempDir,
    started: Arc<tokio::sync::Notify>,
    dropped_early: Arc<AtomicBool>,
}

async fn world() -> World {
    let db = Db::open_in_memory().await.unwrap();
    let bus = EventBus::new(4096);
    let gw = Gateway::new(&db, Arc::new(MemorySecretStore::default()), bus.clone());
    let router = Router::new(&db, gw.clone(), bus.clone());
    let org = OrgService::new(db.clone(), bus.clone());
    let tasks = aai_tasks::TaskService::new(db.clone(), bus.clone());
    let dir = tempfile::tempdir().unwrap();

    let mut registry = ToolRegistry::new(db.pool().clone()).with_events(bus.clone());
    // PowerShell is allowlisted here only so a test can start a process tree.
    let mut shell_policy = ShellPolicy::default();
    let rule: ProgramRule = serde_json::from_value(json!({
        "program": "powershell",
        "allowed_subcommands": null,
        "elevated_subcommands": [],
        "elevated_args": [],
        "routine": "any",
    }))
    .unwrap();
    shell_policy.allowed.push(rule);
    #[allow(clippy::needless_update)]
    let config = BuiltinConfig {
        shell_policy,
        ..Default::default()
    };
    register_builtins(&mut registry, config).unwrap();
    let started = Arc::new(tokio::sync::Notify::new());
    let dropped_early = Arc::new(AtomicBool::new(false));
    registry
        .register(Slow {
            descriptor: ToolDescriptor {
                id: "test.slow".into(),
                name: "Slow".into(),
                description: "Takes a long time.".into(),
                input_schema: json!({"type": "object", "properties": {}}),
                output_description: "text".into(),
                // Every employee with any grant holds the baseline.
                permission: BASELINE_PERMISSIONS[0].into(),
                environment: ExecEnvironment::Workspace,
                timeout: Duration::from_secs(600),
                limits: ResourceLimits::default(),
                risk: RiskLevel::Low,
                effect: Effect::Write,
                version: "0.0.1".into(),
            },
            started: started.clone(),
            dropped_early: dropped_early.clone(),
        })
        .unwrap();
    let registry = Arc::new(registry);
    let stopped = Arc::new(AtomicBool::new(false));
    let cancellation = RunCancellation::new();
    let tools = Arc::new(
        RegistryTools::new(registry.clone(), org.clone(), dir.path(), stopped.clone())
            .with_cancellation(cancellation.clone()),
    );
    let flag = stopped.clone();
    let engine = Engine::new(
        &db,
        bus.clone(),
        Arc::new(RoutedModels::new(&db, router)),
        tools.clone(),
        Arc::new(move |_: &Run| {
            flag.load(Ordering::SeqCst)
                .then(|| "emergency stop is engaged".to_string())
        }),
        EngineConfig::default(),
    );
    let dispatcher = Dispatcher::new(tasks.clone(), engine, Arc::new(OrgStaff::new(org.clone())))
        .with_preparer(tools);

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
        registry,
        cancellation,
        stopped,
        mock,
        company,
        dir,
        started,
        dropped_early,
    }
}

impl World {
    async fn task_for(&self, tools: &[&str]) -> TaskId {
        let mut e = NewEmployee::new(self.company, "Ada", "Developer", RoleKind::Specialist);
        e.profile.tool_permissions = tools.iter().map(|t| t.to_string()).collect();
        let who = self.org.hire_employee(e).await.unwrap().id;
        let mut new = aai_tasks::NewTask::new(self.company, "Build the thing");
        new.status = Some(aai_tasks::TaskStatus::Ready);
        let t = self.tasks.create_task(new).await.unwrap();
        self.tasks.assign(t.id, who).await.unwrap();
        t.id
    }

    async fn run_of(&self, task: TaskId) -> RunId {
        self.dispatcher.open_run(task).await.unwrap().unwrap().id
    }
}

fn call(id: &str, name: &str, args: Value) -> MockStep {
    MockStep::Respond(ChatResponse {
        model: "m".into(),
        message: Message {
            role: Role::Assistant,
            content: vec![ContentPart::ToolCall {
                id: id.into(),
                name: name.into(),
                arguments: args,
            }],
        },
        stop_reason: StopReason::ToolUse,
        usage: Usage {
            input_tokens: Some(1),
            output_tokens: Some(1),
            ..Default::default()
        },
    })
}

/// Start work on `task` in the background.
async fn start_work(
    w: &World,
    task: TaskId,
) -> tokio::task::JoinHandle<aai_core::CoreResult<WorkOutcome>> {
    let dispatcher = w.dispatcher.clone();
    tokio::spawn(async move { dispatcher.work_on(task).await })
}

async fn finish(
    h: tokio::task::JoinHandle<aai_core::CoreResult<WorkOutcome>>,
    cancelled_at: Instant,
) -> WorkOutcome {
    let out = tokio::time::timeout(Duration::from_secs(20), h)
        .await
        .expect("the work ends promptly once its tool call is cancelled")
        .unwrap()
        .unwrap();
    assert!(
        cancelled_at.elapsed() < Duration::from_secs(20),
        "{:?}",
        cancelled_at.elapsed()
    );
    out
}

#[tokio::test]
async fn emergency_stop_aborts_a_running_tool_call() {
    let w = world().await;
    let task = w.task_for(&["fs.read"]).await;
    w.mock
        .push(call("c1", "test_slow", json!({})))
        .push(MockStep::Text("Done.".into()));
    let h = start_work(&w, task).await;
    tokio::time::timeout(Duration::from_secs(10), w.started.notified())
        .await
        .expect("the slow call started");

    // What AppCore::set_emergency_stop(true) does.
    w.stopped.store(true, Ordering::SeqCst);
    w.cancellation.stop_all();
    let out = finish(h, Instant::now()).await;

    assert!(
        w.dropped_early.load(Ordering::SeqCst),
        "the tool's work was dropped"
    );
    assert_eq!(out.run.status, AgentStatus::Paused);
    let exec = w
        .dispatcher
        .engine()
        .store()
        .execution(out.run.id, "c1")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(exec.status, ExecutionStatus::Cancelled);
    let audit = w.registry.audit().for_run(out.run.id).await.unwrap();
    assert_eq!(audit.len(), 1);
    assert_eq!(audit[0].outcome, AuditOutcome::Cancelled);

    // While engaged, any new token is born cancelled; release gives fresh ones.
    assert!(w.cancellation.is_stopped());
    assert!(w.cancellation.app_token().is_cancelled());
    w.cancellation.release();
    w.stopped.store(false, Ordering::SeqCst);
    assert!(!w.cancellation.app_token().is_cancelled());
    assert!(!w.cancellation.run_token(out.run.id).is_cancelled());
}

#[tokio::test]
async fn stopping_one_run_aborts_its_call_and_no_other() {
    let w = world().await;
    let task = w.task_for(&["fs.read"]).await;
    w.mock
        .push(call("c1", "test_slow", json!({})))
        .push(MockStep::Text("Done.".into()));
    let other = w.cancellation.begin_run(RunId::new());
    let h = start_work(&w, task).await;
    tokio::time::timeout(Duration::from_secs(10), w.started.notified())
        .await
        .expect("the slow call started");

    // What AppCore::stop_run does (besides asking the run to pause).
    let run = w.run_of(task).await;
    assert!(w.cancellation.cancel_run(run));
    let out = finish(h, Instant::now()).await;

    assert!(w.dropped_early.load(Ordering::SeqCst));
    assert_eq!(out.run.status, AgentStatus::Paused);
    assert!(
        out.run
            .state
            .status_reason
            .as_deref()
            .unwrap()
            .contains("cancelled")
    );
    let exec = w
        .dispatcher
        .engine()
        .store()
        .execution(out.run.id, "c1")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(exec.status, ExecutionStatus::Cancelled);
    assert!(!other.is_cancelled(), "other runs keep working");
    assert!(!w.cancellation.is_stopped());
}

#[cfg(windows)]
fn process_alive(pid: u32) -> bool {
    let out = std::process::Command::new("tasklist")
        .args(["/FI", &format!("PID eq {pid}"), "/NH", "/FO", "CSV"])
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout).contains(&format!("\"{pid}\""))
}

#[cfg(windows)]
#[tokio::test]
async fn stopping_a_run_kills_the_process_tree_of_its_running_shell_call() {
    let w = world().await;
    let task = w.task_for(&["shell.run"]).await;
    let script = "$p = Start-Process powershell -ArgumentList '-NoProfile','-Command','Start-Sleep 300' -PassThru -WindowStyle Hidden; \
                  Set-Content -Path pid.txt -Value $p.Id; Write-Output 'started'; Start-Sleep 300";
    w.mock
        .push(call(
            "c1",
            "shell_run",
            json!({"program": "powershell", "args": ["-NoProfile", "-Command", script], "timeout_secs": 600}),
        ))
        .push(MockStep::Text("Done.".into()));
    let h = start_work(&w, task).await;

    // Wait for the grandchild to exist.
    let pid_file = w.dir.path().join(w.company.to_string()).join("pid.txt");
    let deadline = Instant::now() + Duration::from_secs(60);
    let pid: u32 = loop {
        if let Some(pid) = std::fs::read_to_string(&pid_file)
            .ok()
            .and_then(|s| s.trim().parse().ok())
        {
            break pid;
        }
        assert!(
            Instant::now() < deadline,
            "the shell call never started its child"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    };
    assert!(process_alive(pid));

    let run = w.run_of(task).await;
    assert!(w.cancellation.cancel_run(run));
    let out = finish(h, Instant::now()).await;
    assert_eq!(out.run.status, AgentStatus::Paused);
    let exec = w
        .dispatcher
        .engine()
        .store()
        .execution(out.run.id, "c1")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(exec.status, ExecutionStatus::Cancelled);

    let mut alive = process_alive(pid);
    for _ in 0..30 {
        if !alive {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
        alive = process_alive(pid);
    }
    assert!(
        !alive,
        "grandchild {pid} survived the stop: the process tree was not killed"
    );
}
