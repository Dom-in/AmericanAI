//! Shared set-up: an application over a temporary data directory, scripted
//! Mock accounts, and the signed-in owner, as the desktop builds them.

use aai_app::AppCore;
use aai_core::id::{CompanyId, EmployeeId, TaskId};
use aai_core::{Event, EventBus};
use aai_gateway::*;
use aai_org::{NewCompany, NewEmployee, RoleKind};
use aai_tasks::{NewTask, TaskStatus};
use async_trait::async_trait;
use serde_json::Value;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub const WAIT: Duration = Duration::from_secs(20);

/// What the desktop does at startup: take the session authority once, create
/// the single local owner on first run, and open the owner's session.
pub async fn owner_session(core: &AppCore) -> aai_security::Actor {
    let authority = core
        .security
        .take_session_authority()
        .expect("the authority is taken once");
    authority.bootstrap_owner("Owner", None).await.unwrap();
    let (session, _token) = authority.start_unlocked_session().await.unwrap();
    session.actor()
}

/// Connect a Mock account offering `models`. Lower priority is preferred.
pub async fn add_mock(
    core: &AppCore,
    name: &str,
    priority: i64,
    models: &[&str],
) -> (ProviderAccount, MockProvider) {
    let mock = MockProvider::new(models);
    let acc = core
        .gateway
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
    core.gateway
        .install_provider(acc.id, Arc::new(mock.clone()));
    core.gateway.discover_models(acc.id).await.unwrap();
    (acc, mock)
}

/// A model reply that calls one tool.
pub fn call(name: &str, args: Value) -> MockStep {
    MockStep::Respond(ChatResponse {
        model: "m".into(),
        message: Message {
            role: Role::Assistant,
            content: vec![ContentPart::ToolCall {
                id: format!("c-{name}"),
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

/// Every tool result in a request, in order.
pub fn tool_results(req: &ChatRequest) -> Vec<(String, String, bool)> {
    req.messages
        .iter()
        .flat_map(|m| m.content.iter())
        .filter_map(|p| match p {
            ContentPart::ToolResult {
                call_id,
                content,
                is_error,
                ..
            } => Some((call_id.clone(), content.clone(), *is_error)),
            _ => None,
        })
        .collect()
}

/// Every tool call the model made in a request's history, as `(id, name)`.
pub fn tool_calls(req: &ChatRequest) -> Vec<(String, String)> {
    req.messages
        .iter()
        .flat_map(|m| m.content.iter())
        .filter_map(|p| match p {
            ContentPart::ToolCall { id, name, .. } => Some((id.clone(), name.clone())),
            _ => None,
        })
        .collect()
}

/// A provider that can run a hook before answering each call.
pub struct Hooked {
    pub inner: MockProvider,
    pub calls: Arc<AtomicUsize>,
    pub on_call: Arc<dyn Fn(usize) -> futures::future::BoxFuture<'static, ()> + Send + Sync>,
}

#[async_trait]
impl ModelProvider for Hooked {
    async fn list_models(&self) -> ProviderResult<Vec<ModelInfo>> {
        self.inner.list_models().await
    }
    async fn chat(&self, req: &ChatRequest) -> ProviderResult<ChatResponse> {
        let n = self.calls.fetch_add(1, Ordering::SeqCst);
        (self.on_call)(n).await;
        self.inner.chat(req).await
    }
    async fn chat_stream(&self, req: &ChatRequest) -> ProviderResult<EventStream> {
        self.inner.chat_stream(req).await
    }
}

/// Records every event published on the bus from the moment it is created.
pub struct EventLog {
    events: Arc<Mutex<Vec<Event>>>,
    lagged: Arc<AtomicUsize>,
}

impl EventLog {
    pub fn start(bus: &EventBus) -> Self {
        let mut rx = bus.subscribe();
        let events: Arc<Mutex<Vec<Event>>> = Arc::default();
        let lagged: Arc<AtomicUsize> = Arc::default();
        let (e, l) = (events.clone(), lagged.clone());
        tokio::spawn(async move {
            loop {
                match rx.recv().await {
                    Ok(ev) => e.lock().unwrap().push(ev),
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(n)) => {
                        l.fetch_add(n as usize, Ordering::SeqCst);
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                }
            }
        });
        Self { events, lagged }
    }

    /// The events so far, after giving the collector a moment to catch up.
    pub async fn snapshot(&self) -> Vec<Event> {
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert_eq!(
            self.lagged.load(Ordering::SeqCst),
            0,
            "the event log lagged"
        );
        self.events.lock().unwrap().clone()
    }
}

/// A plain company with a Mock account and the signed-in owner.
pub struct World {
    pub core: AppCore,
    pub mock: MockProvider,
    pub company: CompanyId,
    pub owner: aai_security::Actor,
    pub dir: tempfile::TempDir,
}

pub async fn world() -> World {
    let dir = tempfile::tempdir().unwrap();
    let core = AppCore::open_in_memory_at(dir.path()).await.unwrap();
    let (_, mock) = add_mock(&core, "Main", 1, &["m"]).await;
    let company = core
        .org
        .create_company(NewCompany::named("Studio"))
        .await
        .unwrap()
        .id;
    let owner = owner_session(&core).await;
    World {
        core,
        mock,
        company,
        owner,
        dir,
    }
}

impl World {
    pub async fn employee(&self, name: &str, tools: &[&str]) -> EmployeeId {
        hire(&self.core, self.company, name, tools).await
    }

    pub async fn task(&self, title: &str, who: EmployeeId, criteria: &[&str]) -> TaskId {
        ready_task(&self.core, self.company, title, who, criteria).await
    }

    pub fn workspace(&self) -> PathBuf {
        self.dir.path().join(self.company.to_string())
    }

    pub async fn status(&self, task: TaskId) -> TaskStatus {
        self.core.tasks.get_task(task).await.unwrap().status
    }

    pub async fn idle(&self) {
        assert!(self.core.wait_for_idle(WAIT).await, "work did not settle");
    }
}

pub async fn hire(core: &AppCore, company: CompanyId, name: &str, tools: &[&str]) -> EmployeeId {
    let mut e = NewEmployee::new(company, name, "Developer", RoleKind::Specialist);
    e.profile.tool_permissions = tools.iter().map(|t| t.to_string()).collect();
    core.org.hire_employee(e).await.unwrap().id
}

/// A ready task with acceptance criteria, assigned by the owner.
pub async fn ready_task(
    core: &AppCore,
    company: CompanyId,
    title: &str,
    who: EmployeeId,
    criteria: &[&str],
) -> TaskId {
    let mut new = NewTask::new(company, title);
    new.status = Some(TaskStatus::Ready);
    new.spec.acceptance_criteria = criteria.iter().map(|c| c.to_string()).collect();
    let t = core.owner_tasks().create_task(new).await.unwrap();
    core.owner_tasks().assign(t.id, who).await.unwrap();
    t.id
}
