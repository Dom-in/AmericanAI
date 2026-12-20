//! An owner's message gets an answer: one run per message or group of
//! messages, notes into work under way, what blocks a reply and why, and
//! that nothing written in the chat approves anything. Mock provider only.

use aai_app::AppCore;
use aai_app::team_chat::{ChatPage, ChatPresence, MessageDelivery, ReplyPath, ReplyState};
use aai_budget::{Limit, Period, Scope};
use aai_comms::{NewMessage, NotificationFilter, NotificationKind, Page, Participant};
use aai_core::id::{CompanyId, EmployeeId, TaskId};
use aai_core::{ApprovalPolicy, CoreError};
use aai_gateway::*;
use aai_org::{NewCompany, NewEmployee, PauseScope, RoleKind};
use aai_security::{
    Actor, CompanyScope, NewCredential, NewUser, Role as UserRole, Secret, SessionAuthority,
};
use aai_tasks::{NewTask, Task, TaskFilter, TaskStatus};
use aai_tools::ApprovalStatus;
use async_trait::async_trait;
use serde_json::json;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

const PASSWORD: &str = "a-long-Passw0rd";
const WAIT: Duration = Duration::from_secs(20);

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

struct World {
    core: AppCore,
    authority: SessionAuthority,
    mock: MockProvider,
    shut: Arc<AtomicBool>,
    company: CompanyId,
    owner: Actor,
    dir: tempfile::TempDir,
}

async fn world() -> World {
    world_with(ApprovalPolicy::default()).await
}

async fn world_with(policy: ApprovalPolicy) -> World {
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
    let company = core.org.create_company(new).await.unwrap().id;
    let authority = core.security.take_session_authority().unwrap();
    let secret = Some(NewCredential::password(PASSWORD));
    let boot = authority.bootstrap_owner("Owner", secret).await.unwrap();
    let login = authority.login(boot.owner.id, &Secret::new(PASSWORD)).await;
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
    async fn hire(&self, name: &str) -> EmployeeId {
        let mut e = NewEmployee::new(self.company, name, "Developer", RoleKind::Specialist);
        e.profile.tool_permissions = vec!["fs.read".into(), "fs.list".into(), "fs.write".into()];
        self.core.org.hire_employee(e).await.unwrap().id
    }

    async fn say(&self, to: EmployeeId, text: &str) -> aai_comms::Message {
        self.core
            .team_chat_post(&self.owner, to, text)
            .await
            .unwrap()
    }

    async fn page(&self, with: EmployeeId) -> ChatPage {
        self.core
            .team_chat_page(&self.owner, with, Page::default())
            .await
            .unwrap()
    }

    /// The conversation once `ready` holds for it.
    async fn until(&self, with: EmployeeId, ready: impl Fn(&ChatPage) -> bool) -> ChatPage {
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

    async fn tasks(&self) -> Vec<Task> {
        let all = TaskFilter::company(self.company);
        self.core.tasks.list_tasks(&all).await.unwrap()
    }

    async fn runs(&self) -> usize {
        let mut n = 0;
        for t in self.tasks().await {
            let runs = self.core.engine.store().list_for_task(t.id).await;
            n += runs.unwrap().len();
        }
        n
    }

    /// Long enough for a message to have been taken up.
    async fn settle(&self) {
        tokio::time::sleep(Duration::from_millis(1800)).await;
        assert!(self.core.wait_for_idle(WAIT).await, "work did not settle");
    }

    fn model_saw(&self, text: &str) -> bool {
        let seen = |r: &ChatRequest| r.messages.iter().any(|m| m.text().contains(text));
        self.mock.requests().iter().any(seen)
    }

    async fn busy_task(&self, who: EmployeeId) -> TaskId {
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
    async fn model_called(&self, before: usize) {
        let deadline = tokio::time::Instant::now() + WAIT;
        while self.mock.requests().len() <= before {
            assert!(tokio::time::Instant::now() < deadline, "no model call");
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }

    fn open(&self) {
        self.shut.store(false, Ordering::SeqCst);
    }
}

fn call(name: &str, args: serde_json::Value) -> MockStep {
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

fn delivery(page: &ChatPage, message: &aai_comms::Message) -> (MessageDelivery, Option<String>) {
    let d = page.deliveries.iter().find(|d| d.message_id == message.id);
    let d = d.expect("the message has a delivery");
    (d.state, d.reason.clone())
}

#[tokio::test]
async fn an_idle_employee_answers_messages_sent_together_with_exactly_one_run() {
    let w = world().await;
    let ada = w.hire("Ada").await;
    w.mock
        .push(MockStep::Text("Good morning, all is well.".into()));
    let first = w.say(ada, "Good morning").await;
    let second = w.say(ada, "How is the release going?").await;

    let page = w.until(ada, |p| p.messages.len() == 3).await;
    assert_eq!(page.messages[2].author, Participant::Employee { id: ada });
    assert_eq!(page.messages[2].body, "Good morning, all is well.");
    assert_eq!(page.unread, 1);
    assert_eq!(delivery(&page, &first).0, MessageDelivery::Read);
    assert_eq!(delivery(&page, &second).0, MessageDelivery::Read);

    let page = w
        .until(ada, |p| {
            p.replies.iter().all(|r| r.state == ReplyState::Done)
        })
        .await;
    assert_eq!(page.replies.len(), 1);
    let reply = &page.replies[0];
    assert_eq!(reply.path, ReplyPath::Engine);
    assert_eq!(reply.message_id, Some(page.messages[2].id));
    assert_eq!((reply.steps, &reply.reason), (1, &None));
    assert!(reply.ended_at.is_some() && reply.model.is_some());
    assert!(w.model_saw("Good morning") && w.model_saw("How is the release going?"));

    w.settle().await;
    let tasks = w.tasks().await;
    assert_eq!(tasks.len(), 1);
    assert_eq!(tasks[0].spec.kind.as_deref(), Some("chat_reply"));
    assert_eq!(tasks[0].status, TaskStatus::Completed);
    assert_eq!(w.runs().await, 1);
    // The unread message is the notice; its completion is not one more.
    let all = w
        .core
        .notifications
        .list(&NotificationFilter::default())
        .await;
    let done = |n: &aai_comms::Notification| n.kind == NotificationKind::TaskCompleted;
    assert!(!all.unwrap().iter().any(done));

    // The next message is answered with the conversation as context.
    w.mock.push(MockStep::Text("On Friday.".into()));
    w.say(ada, "When does it ship?").await;
    w.until(ada, |p| p.messages.len() == 5).await;
    w.settle().await;
    assert_eq!(w.runs().await, 2);
    let last = w.mock.requests().pop().unwrap();
    let text: String = last.messages.iter().map(|m| m.text()).collect();
    assert!(
        last.system
            .as_deref()
            .unwrap_or_default()
            .contains("all is well")
            || text.contains("all is well"),
        "the earlier answer is in the context"
    );
}

#[tokio::test]
async fn what_an_employee_writes_starts_nothing() {
    let w = world().await;
    let ada = w.hire("Ada").await;
    let ch = w
        .core
        .comms
        .direct_channel(ada.into(), Participant::Owner)
        .await
        .unwrap();
    let hello = NewMessage::chat(ch.id, ada.into(), "I am ready for work");
    w.core.comms.post(hello).await.unwrap();
    w.settle().await;
    assert!(w.tasks().await.is_empty());
    assert!(w.mock.requests().is_empty());
    assert!(w.page(ada).await.deliveries.is_empty());
}

#[tokio::test]
async fn a_message_during_work_becomes_a_note_of_that_run() {
    let w = world().await;
    let ada = w.hire("Ada").await;
    w.mock.push(call("fs_list", json!({"path": "."})));
    let task = w.busy_task(ada).await;
    let sent = w.say(ada, "Use British spelling").await;
    let page = w
        .until(ada, |p| p.deliveries[0].state == MessageDelivery::NextStep)
        .await;
    assert_eq!(page.deliveries[0].task_id, Some(task));
    assert!(page.replies.is_empty(), "no reply run for it");
    assert!(!w.model_saw("Use British spelling"));

    w.open();
    assert!(w.core.wait_for_idle(WAIT).await);
    let page = w.page(ada).await;
    assert_eq!(delivery(&page, &sent), (MessageDelivery::Read, None));
    let notes = w.core.task_notes(task).await.unwrap();
    assert_eq!(notes.len(), 1);
    assert_eq!(notes[0].note.delivered_run_id, page.deliveries[0].run_id);
    assert!(w.model_saw("Use British spelling"));
    assert_eq!((w.tasks().await.len(), w.runs().await), (1, 1));
}

#[tokio::test]
async fn the_emergency_stop_holds_messages_until_the_owner_sends_them() {
    let w = world().await;
    let ada = w.hire("Ada").await;
    // Queued in a run when the stop comes, and sent while it is on.
    w.mock.push(call("fs_list", json!({"path": "."})));
    let task = w.busy_task(ada).await;
    let queued = w.say(ada, "First").await;
    w.until(ada, |p| p.deliveries[0].state == MessageDelivery::NextStep)
        .await;
    w.core.set_emergency_stop(true).await.unwrap();
    let during = w.say(ada, "Second").await;
    w.open();
    let page = w
        .until(ada, |p| {
            p.deliveries
                .iter()
                .all(|d| d.state == MessageDelivery::Held)
        })
        .await;
    for m in [&queued, &during] {
        let why = delivery(&page, m).1.unwrap();
        assert!(why.contains("emergency stop"), "{why}");
    }
    let refused = w.core.team_chat_send_held(&w.owner, ada).await;
    assert!(
        matches!(&refused, Err(CoreError::Conflict(m)) if m.contains("emergency stop")),
        "{refused:?}"
    );
    assert!(w.core.wait_for_idle(WAIT).await);
    w.core.stop_task_work(task, WAIT).await.unwrap();

    // Releasing it sends nothing.
    w.core.set_emergency_stop(false).await.unwrap();
    w.settle().await;
    let page = w.page(ada).await;
    assert!(
        page.deliveries
            .iter()
            .all(|d| d.state == MessageDelivery::Held)
    );
    assert!(!w.model_saw("First") && !w.model_saw("Second"));

    // A click does.
    assert_eq!(w.core.team_chat_send_held(&w.owner, ada).await.unwrap(), 2);
    w.until(ada, |p| p.messages.len() == 3).await;
    assert!(w.model_saw("First") && w.model_saw("Second"));
}

#[tokio::test]
async fn a_pause_holds_messages_and_says_so() {
    let w = world().await;
    let ada = w.hire("Ada").await;
    let scope = PauseScope::Employee(ada);
    w.core
        .pause_work(scope, "On holiday", &w.owner)
        .await
        .unwrap();
    let sent = w.say(ada, "Are you there?").await;
    let page = w
        .until(ada, |p| p.deliveries[0].state == MessageDelivery::Held)
        .await;
    let why = delivery(&page, &sent).1.unwrap();
    assert!(why.contains("On holiday"), "{why}");
    assert!(w.core.team_chat_send_held(&w.owner, ada).await.is_err());
    w.core.resume_work(scope, "back", &w.owner).await.unwrap();
    w.settle().await;
    assert!(w.mock.requests().is_empty(), "resuming sends nothing");
    w.core.team_chat_send_held(&w.owner, ada).await.unwrap();
    w.until(ada, |p| p.messages.len() == 2).await;
}

#[tokio::test]
async fn a_spent_budget_stops_the_reply_with_the_reason_and_calls_no_model() {
    let w = world().await;
    let ada = w.hire("Ada").await;
    w.core
        .budget
        .set_cap(
            Scope::company(w.company),
            Period::Monthly,
            Limit::Tokens { tokens: 1 },
            &w.owner,
        )
        .await
        .unwrap();
    w.say(ada, "Write me a poem").await;
    let page = w
        .until(ada, |p| {
            p.replies.iter().any(|r| r.state == ReplyState::Waiting)
        })
        .await;
    let why = page.replies[0].reason.clone().unwrap_or_default();
    assert!(why.to_lowercase().contains("budget"), "{why}");
    w.settle().await;
    assert!(w.mock.requests().is_empty(), "no model was called");
    assert_eq!(w.runs().await, 1, "and it is not tried over and over");
    assert_eq!(w.page(ada).await.messages.len(), 1);
}

#[tokio::test]
async fn yes_approved_approves_nothing() {
    let w = world_with(ApprovalPolicy::AlwaysAsk).await;
    let ada = w.hire("Ada").await;
    w.mock
        .push(call("fs_write", json!({"path": "n.txt", "content": "hi"})))
        .push(MockStep::Text("Written.".into()));
    w.say(ada, "Write n.txt").await;
    let page = w
        .until(ada, |p| {
            p.replies.iter().any(|r| r.state == ReplyState::Waiting)
        })
        .await;
    let run = page.replies[0].run_id.unwrap();
    let before = w.core.org.get_employee(ada).await.unwrap().profile;
    let calls = w.mock.requests().len();

    let view = w.core.team_chat_run(&w.owner, run).await.unwrap();
    assert_eq!(view.state, ReplyState::Waiting);
    assert_eq!(view.approvals.len(), 1);
    assert_eq!(view.approvals[0].tool, "fs.write");
    let list = w.core.team_chat_list(&w.owner).await.unwrap();
    let presence = list.companies[0].employees[0].activity.presence;
    assert_eq!(presence, ChatPresence::WaitingForYou);

    let yes = w.say(ada, "yes, approved").await;
    let page = w
        .until(ada, |p| delivery(p, &yes).0 == MessageDelivery::NextStep)
        .await;
    assert!(delivery(&page, &yes).1.unwrap().contains("decision"));
    w.settle().await;
    let pending = w.core.approvals_pending(Some(w.company)).await.unwrap();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].request.status, ApprovalStatus::Pending);
    let file = w.dir.path().join(w.company.to_string()).join("n.txt");
    assert!(!file.exists());
    assert_eq!(w.mock.requests().len(), calls, "nothing went on");
    let after = w.core.org.get_employee(ada).await.unwrap().profile;
    assert_eq!(after, before);

    // The approval itself does it, and the same run answers.
    w.core
        .approve_tool_call(&w.owner, pending[0].request.id, None)
        .await
        .unwrap();
    let page = w.until(ada, |p| p.messages.len() == 3).await;
    assert_eq!(page.messages[2].body, "Written.");
    assert!(file.exists());
    assert_eq!(delivery(&page, &yes).0, MessageDelivery::Read);
    assert_eq!(w.runs().await, 1);
    let view = w.core.team_chat_run(&w.owner, run).await.unwrap();
    assert!(view.approvals.is_empty());
    assert!(
        view.calls
            .iter()
            .any(|c| c.target.as_deref() == Some("n.txt"))
    );
}

#[tokio::test]
async fn stopping_a_reply_says_so_and_holds_what_was_not_read() {
    let w = world().await;
    let ada = w.hire("Ada").await;
    w.mock.push(call("fs_list", json!({"path": "."})));
    w.shut.store(true, Ordering::SeqCst);
    w.say(ada, "Look around").await;
    w.model_called(0).await;
    let later = w.say(ada, "And count the files").await;
    w.until(ada, |p| delivery(p, &later).0 == MessageDelivery::NextStep)
        .await;
    w.core.team_chat_stop(&w.owner, ada).await.unwrap();
    w.open();
    let page = w
        .until(ada, |p| {
            p.replies.iter().any(|r| r.state == ReplyState::Stopped)
        })
        .await;
    assert!(page.replies[0].reason.is_some());
    let (state, why) = delivery(&page, &later);
    assert_eq!(state, MessageDelivery::Held);
    assert!(why.is_some());
    w.settle().await;
    assert!(!w.model_saw("count the files"));
    assert!(w.core.team_chat_stop(&w.owner, ada).await.is_err());
}

#[tokio::test]
async fn with_waking_switched_off_only_the_owners_click_starts_a_reply() {
    let w = world().await;
    let ada = w.hire("Ada").await;
    assert!(w.core.team_chat_wakes().await.unwrap(), "on by default");
    let denied = w
        .core
        .set_team_chat_wakes(&Actor::Employee(ada), false)
        .await;
    assert!(denied.is_err());
    w.core.set_team_chat_wakes(&w.owner, false).await.unwrap();
    let sent = w.say(ada, "Hello").await;
    let page = w
        .until(ada, |p| p.deliveries[0].state == MessageDelivery::Held)
        .await;
    assert!(delivery(&page, &sent).1.unwrap().contains("switched off"));
    assert!(w.tasks().await.is_empty());
    w.core.team_chat_send_held(&w.owner, ada).await.unwrap();
    w.until(ada, |p| p.messages.len() == 2).await;
}

#[tokio::test]
async fn replies_need_a_signed_in_person() {
    let w = world().await;
    let ada = w.hire("Ada").await;
    w.say(ada, "Hello").await;
    let page = w.until(ada, |p| p.messages.len() == 2).await;
    let run = page.replies[0].run_id.unwrap();
    for actor in [Actor::System, Actor::Employee(ada)] {
        assert!(w.core.team_chat_run(&actor, run).await.is_err());
        assert!(w.core.team_chat_stop(&actor, ada).await.is_err());
        assert!(w.core.team_chat_send_held(&actor, ada).await.is_err());
    }
}

#[tokio::test]
async fn a_manager_gets_their_own_answer_and_is_not_taken_for_the_owner() {
    let w = world().await;
    let ada = w.hire("Ada").await;
    let new = NewUser {
        display_name: "Mia".into(),
        role: UserRole::Manager,
        scope: CompanyScope::only([w.company]),
        credential: NewCredential::password(PASSWORD),
    };
    let mia = w.core.security.create_user(&w.owner, new).await.unwrap().id;
    let mia = w
        .authority
        .login(mia, &Secret::new(PASSWORD))
        .await
        .unwrap()
        .0
        .actor();
    w.mock
        .push(MockStep::Text("For the owner".into()))
        .push(MockStep::Text("For Mia".into()));
    w.say(ada, "The salaries are secret").await;
    w.core
        .team_chat_post(&mia, ada, "What are the salaries?")
        .await
        .unwrap();
    let page = w.until(ada, |p| p.messages.len() == 2).await;
    assert_eq!(page.messages[1].body, "For the owner");
    let deadline = tokio::time::Instant::now() + WAIT;
    let theirs = loop {
        let page = w
            .core
            .team_chat_page(&mia, ada, Page::default())
            .await
            .unwrap();
        if page.messages.len() == 2 {
            break page;
        }
        assert!(tokio::time::Instant::now() < deadline, "{page:#?}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    };
    assert_eq!(theirs.messages[1].body, "For Mia");
    assert_eq!(theirs.replies.len(), 1);
    w.settle().await;
    assert_eq!(w.page(ada).await.messages.len(), 2);
    assert_eq!(w.runs().await, 2, "one answer each");

    let requests = w.mock.requests();
    let text = |r: &ChatRequest| {
        let said: String = r.messages.iter().map(|m| m.text()).collect();
        format!("{}{said}", r.system.clone().unwrap_or_default())
    };
    let hers = text(&requests[1]);
    assert!(hers.contains("Note from Mia (manager), who is not the owner"));
    assert!(!hers.contains("Note from the owner"));
    assert!(
        !hers.contains("The salaries are secret"),
        "nothing of the owner's conversation reaches the answer to Mia"
    );
}
