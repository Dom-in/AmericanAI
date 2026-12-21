//! A company, a signed-in owner and a mock model whose answers can be held
//! back, for the chat tests.

#![allow(dead_code)]

use aai_app::AppCore;
use aai_app::team_chat::{ChatPage, HoldCause, MessageDelivery};
use aai_comms::Page;
use aai_core::ApprovalPolicy;
use aai_core::id::{CompanyId, EmployeeId, TaskId};
use aai_gateway::*;
use aai_org::{NewCompany, NewEmployee, RoleKind};
use aai_security::{Actor, NewCredential, Secret, SessionAuthority};
use aai_tasks::{NewTask, Task, TaskFilter, TaskStatus};
use async_trait::async_trait;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

pub const PASSWORD: &str = "a-long-Passw0rd";
const TOOLS: [&str; 3] = ["fs.read", "fs.list", "fs.write"];
pub const WAIT: Duration = Duration::from_secs(20);

/// The mock, which can be told to hold its answers back.
struct Gated {
    inner: MockProvider,
    shut: Arc<AtomicBool>,
}

#[async_trait]
impl ModelProvider for Gated {
    async fn list_models(&self) -> ProviderResult<Vec<ModelInfo>> {
        self.inner.list_models().await
    }
    async fn chat(&self, req: &ChatRequest) -> ProviderResult<ChatResponse> {
        let answer = self.inner.chat(req).await;
        while self.shut.load(Ordering::SeqCst) {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        answer
    }
    async fn chat_stream(&self, req: &ChatRequest) -> ProviderResult<EventStream> {
        self.inner.chat_stream(req).await
    }
}

pub struct World {
    pub core: AppCore,
    pub authority: SessionAuthority,
    pub mock: MockProvider,
    pub shut: Arc<AtomicBool>,
    pub company: CompanyId,
    pub owner: Actor,
    pub dir: tempfile::TempDir,
}

pub async fn world() -> World {
    world_with(ApprovalPolicy::default()).await
}

pub async fn world_with(policy: ApprovalPolicy) -> World {
    let dir = tempfile::tempdir().unwrap();
    let core = AppCore::open_in_memory_at(dir.path()).await.unwrap();
    let mock = MockProvider::new(&["m"]);
    let shut = Arc::new(AtomicBool::new(false));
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
    let gated = Gated {
        inner: mock.clone(),
        shut: shut.clone(),
    };
    core.gateway.install_provider(acc.id, Arc::new(gated));
    core.gateway.discover_models(acc.id).await.unwrap();
    let mut new = NewCompany::named("Studio");
    new.policy.approval_policy = policy;
    for tool in TOOLS.map(String::from) {
        if !new.policy.allowed_tools.contains(&tool) {
            new.policy.allowed_tools.push(tool);
        }
    }
    let company = core.org.create_company(new).await.unwrap().id;
    let authority = core.security.take_session_authority().unwrap();
    let secret = Some(NewCredential::password(PASSWORD));
    let boot = authority.bootstrap_owner("Owner", secret).await.unwrap();
    let login = authority
        .login(boot.owner.id, &Secret::new(PASSWORD.to_string()))
        .await;
    let owner = login.unwrap().0.actor();
    World {
        core,
        authority,
        mock,
        shut,
        company,
        owner,
        dir,
    }
}

impl World {
    pub async fn hire(&self, name: &str) -> EmployeeId {
        let mut e = NewEmployee::new(self.company, name, "Developer", RoleKind::Specialist);
        e.profile.tool_permissions = TOOLS.map(String::from).to_vec();
        self.core.org.hire_employee(e).await.unwrap().id
    }

    pub async fn say(&self, to: EmployeeId, text: &str) -> aai_comms::Message {
        self.core
            .team_chat_post(&self.owner, to, text)
            .await
            .unwrap()
    }

    pub async fn page(&self, with: EmployeeId) -> ChatPage {
        self.core
            .team_chat_page(&self.owner, with, Page::default())
            .await
            .unwrap()
    }

    /// The conversation once `ready` holds for it.
    pub async fn until(&self, with: EmployeeId, ready: impl Fn(&ChatPage) -> bool) -> ChatPage {
        let deadline = tokio::time::Instant::now() + WAIT;
        loop {
            let page = self.page(with).await;
            if ready(&page) {
                return page;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "it did not happen: {page:#?}"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    pub async fn tasks(&self) -> Vec<Task> {
        let all = TaskFilter::company(self.company);
        self.core.tasks.list_tasks(&all).await.unwrap()
    }

    pub async fn runs(&self) -> usize {
        let mut n = 0;
        for t in self.tasks().await {
            let runs = self.core.engine.store().list_for_task(t.id).await;
            n += runs.unwrap().len();
        }
        n
    }

    /// Long enough for a message to have been taken up.
    pub async fn settle(&self) {
        tokio::time::sleep(Duration::from_millis(1800)).await;
        assert!(self.core.wait_for_idle(WAIT).await, "work did not settle");
    }

    pub fn model_saw(&self, text: &str) -> bool {
        let seen = |r: &ChatRequest| r.messages.iter().any(|m| m.text().contains(text));
        self.mock.requests().iter().any(seen)
    }

    pub async fn busy_task(&self, who: EmployeeId) -> TaskId {
        let mut new = NewTask::new(self.company, "Tidy the notes");
        new.status = Some(TaskStatus::Ready);
        let t = self.core.owner_tasks().create_task(new).await.unwrap().id;
        self.core.owner_tasks().assign(t, who).await.unwrap();
        self.shut.store(true, Ordering::SeqCst);
        let before = self.mock.requests().len();
        self.core.start_task_work(t).await.unwrap();
        self.model_called(before).await;
        t
    }

    /// Wait until the model has been asked more than `before` times.
    pub async fn model_called(&self, before: usize) {
        let deadline = tokio::time::Instant::now() + WAIT;
        while self.mock.requests().len() <= before {
            assert!(tokio::time::Instant::now() < deadline, "no model call");
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }

    pub fn open(&self) {
        self.shut.store(false, Ordering::SeqCst);
    }
}

pub fn call(name: &str, args: serde_json::Value) -> MockStep {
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
            input_tokens: Some(1),
            output_tokens: Some(1),
            ..Default::default()
        },
    })
}

/// Why a message waits or is held, as the code the screens translate.
pub fn cause(page: &ChatPage, message: &aai_comms::Message) -> Option<HoldCause> {
    let d = page.deliveries.iter().find(|d| d.message_id == message.id);
    d.expect("the message has a delivery").cause
}

pub fn delivery(
    page: &ChatPage,
    message: &aai_comms::Message,
) -> (MessageDelivery, Option<String>) {
    let d = page.deliveries.iter().find(|d| d.message_id == message.id);
    let d = d.expect("the message has a delivery");
    (d.state, d.reason.clone())
}
