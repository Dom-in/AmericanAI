//! Quitting while employees work (v0.1.2): everything stops after its
//! current step, is kept, and can be started again. Also which work counts
//! as moving, for keeping the computer awake.

use aai_app::AppCore;
use aai_core::id::{CompanyId, EmployeeId, TaskId};
use aai_gateway::*;
use aai_org::{NewCompany, NewEmployee, PauseScope, RoleKind};
use aai_runtime::AgentStatus;
use aai_tasks::{NewTask, TaskStatus};
use async_trait::async_trait;
use serde_json::json;
use std::sync::Arc;
use std::time::Duration;

const WAIT: Duration = Duration::from_secs(30);

/// Answers only when the gate opens: work that is in the middle of a step.
struct Gated {
    inner: MockProvider,
    gate: Arc<tokio::sync::Semaphore>,
    /// Told when a step asks the model.
    asked: Arc<tokio::sync::Notify>,
}

#[async_trait]
impl ModelProvider for Gated {
    async fn list_models(&self) -> ProviderResult<Vec<ModelInfo>> {
        self.inner.list_models().await
    }
    async fn chat(&self, req: &ChatRequest) -> ProviderResult<ChatResponse> {
        self.asked.notify_one();
        self.gate.acquire().await.expect("the gate").forget();
        self.inner.chat(req).await
    }
    async fn chat_stream(&self, req: &ChatRequest) -> ProviderResult<EventStream> {
        self.inner.chat_stream(req).await
    }
}

struct World {
    core: AppCore,
    company: CompanyId,
    owner: aai_security::Actor,
    mock: MockProvider,
    gate: Arc<tokio::sync::Semaphore>,
    asked: Arc<tokio::sync::Notify>,
    _dir: tempfile::TempDir,
}

async fn world() -> World {
    let dir = tempfile::tempdir().unwrap();
    let core = AppCore::open_in_memory_at(dir.path()).await.unwrap();
    let authority = core.security.take_session_authority().unwrap();
    authority.bootstrap_owner("Owner", None).await.unwrap();
    let (session, _token) = authority.start_unlocked_session().await.unwrap();
    let mock = MockProvider::new(&["m"]);
    let acc = core
        .gateway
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
    let gate = Arc::new(tokio::sync::Semaphore::new(0));
    let asked = Arc::new(tokio::sync::Notify::new());
    core.gateway.install_provider(
        acc.id,
        Arc::new(Gated {
            inner: mock.clone(),
            gate: gate.clone(),
            asked: asked.clone(),
        }),
    );
    core.gateway.discover_models(acc.id).await.unwrap();
    let company = core
        .org
        .create_company(NewCompany::named("Studio"))
        .await
        .unwrap()
        .id;
    World {
        core,
        company,
        owner: session.actor(),
        mock,
        gate,
        asked,
        _dir: dir,
    }
}

impl World {
    async fn working(&self, name: &str, title: &str) -> TaskId {
        let e = NewEmployee::new(self.company, name, "Developer", RoleKind::Specialist);
        let who: EmployeeId = self.core.org.hire_employee(e).await.unwrap().id;
        let mut new = NewTask::new(self.company, title);
        new.status = Some(TaskStatus::Ready);
        let t = self.core.owner_tasks().create_task(new).await.unwrap();
        self.core.owner_tasks().assign(t.id, who).await.unwrap();
        self.core.start_task_work(t.id).await.unwrap();
        t.id
    }

    fn progress(&self) {
        self.mock.push(MockStep::Respond(ChatResponse {
            model: "m".into(),
            message: Message {
                role: Role::Assistant,
                content: vec![ContentPart::ToolCall {
                    id: "c1".into(),
                    name: "record_progress".into(),
                    arguments: json!({"activity": "researching", "completed": ["read the brief"]}),
                }],
            },
            stop_reason: StopReason::ToolUse,
            usage: Usage {
                input_tokens: Some(1),
                output_tokens: Some(1),
                ..Default::default()
            },
        }));
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn stopping_everything_waits_for_the_step_and_keeps_the_work() {
    let w = world().await;
    w.progress();
    w.progress();
    let a = w.working("Ada", "Write the docs").await;
    let b = w.working("Bo", "Fix the header").await;
    let names: Vec<_> = w
        .core
        .working_now()
        .await
        .into_iter()
        .map(|n| (n.employee.unwrap(), n.task))
        .collect();
    assert!(
        names.contains(&("Ada".into(), "Write the docs".into())),
        "{names:?}"
    );
    assert!(
        names.contains(&("Bo".into(), "Fix the header".into())),
        "{names:?}"
    );

    // The steps end while the app is waiting for them.
    let gate = w.gate.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(300)).await;
        gate.add_permits(100);
    });
    let report = w.core.stop_all_work(WAIT).await.unwrap();
    assert!(report.finished(), "{report:?}");
    assert!(w.core.work_running().is_empty());

    for task in [a, b] {
        let view = w.core.task_view(task).await.unwrap();
        assert_eq!(view.runs[0].status, AgentStatus::Paused);
        assert_eq!(view.detail.task.status, TaskStatus::Waiting);
    }
    // It goes on later, in the same run.
    w.mock.push(MockStep::Text("Done.".into()));
    w.core.start_task_work(a).await.unwrap();
    assert!(w.core.wait_for_idle(WAIT).await);
    let view = w.core.task_view(a).await.unwrap();
    assert_eq!(
        (view.runs.len(), view.runs[0].status),
        (1, AgentStatus::Completed)
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_step_that_takes_too_long_is_reported_and_not_cut_off() {
    let w = world().await;
    w.progress();
    let task = w.working("Ada", "Write the docs").await;
    // In the middle of a step: before one began, a stop ends the work at once.
    w.asked.notified().await;
    let report = w
        .core
        .stop_all_work(Duration::from_millis(300))
        .await
        .unwrap();
    assert!(!report.finished());
    assert_eq!(report.still_working.len(), 1);
    assert_eq!(report.still_working[0].task_id, task);
    assert!(w.core.is_task_running(task), "nothing was killed");

    // Waiting longer works.
    w.gate.add_permits(100);
    assert!(w.core.stop_all_work(WAIT).await.unwrap().finished());
}

#[tokio::test(flavor = "multi_thread")]
async fn with_nothing_running_there_is_nothing_to_wait_for() {
    let w = world().await;
    assert!(
        w.core
            .stop_all_work(Duration::ZERO)
            .await
            .unwrap()
            .finished()
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn stopped_and_paused_work_does_not_count_as_moving() {
    let w = world().await;
    w.progress();
    w.working("Ada", "Write the docs").await;
    assert_eq!(w.core.work_advancing().len(), 1);

    // Paused: at once, although the step in flight has not ended yet.
    let scope = PauseScope::Company(w.company);
    w.core.pause_work(scope, "lunch", &w.owner).await.unwrap();
    assert_eq!(w.core.work_running().len(), 1);
    assert!(w.core.work_advancing().is_empty());
    w.core.resume_work(scope, "", &w.owner).await.unwrap();
    assert_eq!(w.core.work_advancing().len(), 1);

    // The emergency stop: likewise.
    w.core.set_emergency_stop(true).await.unwrap();
    assert!(w.core.work_advancing().is_empty());
    w.core.set_emergency_stop(false).await.unwrap();

    w.gate.add_permits(100);
    assert!(w.core.stop_all_work(WAIT).await.unwrap().finished());
    assert!(w.core.work_advancing().is_empty());
}
