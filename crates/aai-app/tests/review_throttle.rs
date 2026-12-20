//! Review-capacity throttle (aai-app `review_throttle`), end to end against a
//! mock provider: new starts wait while the review inbox is at the company's
//! limit, start again when it drops, and work already under way is never held.

use aai_app::AppCore;
use aai_core::CoreError;
use aai_core::id::{CompanyId, EmployeeId, TaskId};
use aai_gateway::*;
use aai_org::{CompanyPatch, NewCompany, NewEmployee, RoleKind};
use aai_tasks::{NewTask, TaskStatus, Transition};
use aai_tools::ApprovalStatus;
use serde_json::json;
use std::sync::Arc;
use std::time::Duration;

const WAIT: Duration = Duration::from_secs(20);

struct World {
    core: AppCore,
    company: CompanyId,
    owner: aai_security::Actor,
    mock: MockProvider,
    dir: tempfile::TempDir,
}

async fn world() -> World {
    let dir = tempfile::tempdir().unwrap();
    let core = AppCore::open_in_memory_at(dir.path()).await.unwrap();
    let company = core
        .org
        .create_company(NewCompany::named("Studio"))
        .await
        .unwrap()
        .id;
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
    core.gateway
        .install_provider(acc.id, Arc::new(mock.clone()));
    core.gateway.discover_models(acc.id).await.unwrap();
    std::fs::create_dir_all(dir.path().join(company.to_string())).unwrap();
    World {
        core,
        company,
        owner: session.actor(),
        mock,
        dir,
    }
}

impl World {
    async fn employee(&self, name: &str) -> EmployeeId {
        let mut e = NewEmployee::new(self.company, name, "Developer", RoleKind::Specialist);
        e.profile.tool_permissions = vec!["fs.read".into(), "fs.write".into()];
        self.core.org.hire_employee(e).await.unwrap().id
    }

    async fn task(&self, title: &str, who: EmployeeId) -> TaskId {
        let mut new = NewTask::new(self.company, title);
        new.status = Some(TaskStatus::Ready);
        let t = self.core.owner_tasks().create_task(new).await.unwrap();
        self.core.owner_tasks().assign(t.id, who).await.unwrap();
        t.id
    }

    /// Handed-in work waiting for review, made without running anything.
    async fn in_review(&self, title: &str, who: EmployeeId) -> TaskId {
        let id = self.task(title, who).await;
        let tasks = self.core.owner_tasks();
        tasks
            .transition(id, Transition::to(TaskStatus::InProgress))
            .await
            .unwrap();
        tasks
            .transition(id, Transition::to(TaskStatus::Reviewing))
            .await
            .unwrap();
        id
    }

    async fn cancel(&self, id: TaskId) {
        self.core
            .owner_tasks()
            .transition(id, Transition::to(TaskStatus::Cancelled))
            .await
            .unwrap();
    }

    async fn set_limit(&self, limit: Option<u32>) {
        let mut policy = self
            .core
            .org
            .get_company(self.company)
            .await
            .unwrap()
            .policy;
        policy.review_backlog_limit = limit;
        self.core
            .org
            .update_company(
                self.company,
                CompanyPatch {
                    policy: Some(policy),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
    }

    async fn status(&self, task: TaskId) -> TaskStatus {
        self.core.tasks.get_task(task).await.unwrap().status
    }

    async fn until_status(&self, task: TaskId, want: TaskStatus) {
        let deadline = tokio::time::Instant::now() + WAIT;
        while self.status(task).await != want {
            assert!(
                tokio::time::Instant::now() < deadline,
                "task stayed {:?}",
                self.status(task).await
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }
}

fn tool_call(name: &str, args: serde_json::Value) -> MockStep {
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

#[tokio::test]
async fn off_by_default_a_full_review_queue_holds_nothing() {
    let w = world().await;
    let ada = w.employee("Ada").await;
    for i in 0..3 {
        w.in_review(&format!("Handed in {i}"), ada).await;
    }
    assert_eq!(w.core.review_inbox_count(w.company).await.unwrap(), 3);
    w.mock.push(MockStep::Text("Done.".into()));
    let bob = w.employee("Bob").await;
    let t = w.task("New work", bob).await;
    w.core.start_task_work(t).await.unwrap();
    assert!(w.core.wait_for_idle(WAIT).await);
    assert_eq!(w.status(t).await, TaskStatus::Completed);
    assert!(w.core.work_review_waits(Some(w.company)).is_empty());
}

#[tokio::test]
async fn a_new_start_waits_at_the_limit_and_starts_when_the_queue_drops_below_it() {
    let w = world().await;
    w.set_limit(Some(2)).await;
    let ada = w.employee("Ada").await;
    let first = w.in_review("Handed in 1", ada).await;
    w.in_review("Handed in 2", ada).await;
    let bob = w.employee("Bob").await;
    let t = w.task("New work", bob).await;

    let held = w.core.start_task_work(t).await.unwrap_err();
    assert!(
        matches!(&held, CoreError::Conflict(m) if m.contains("review queue") && m.contains("2 item(s)")),
        "{held}"
    );
    assert!(!w.core.is_task_running(t));
    assert_eq!(w.status(t).await, TaskStatus::Assigned, "left as it was");
    let waits = w.core.work_review_waits(Some(w.company));
    assert_eq!(waits.len(), 1, "{waits:?}");
    assert_eq!(
        (
            waits[0].task_id,
            waits[0].limit,
            waits[0].waiting_for_review
        ),
        (t, 2, 2)
    );
    assert!(waits[0].reason.starts_with("Waits: your review queue"));
    assert!(w.core.work_review_waits(Some(CompanyId::new())).is_empty());

    // The queue drops to N-1: the held task starts on its own.
    w.mock.push(MockStep::Text("Done.".into()));
    w.cancel(first).await;
    w.until_status(t, TaskStatus::Completed).await;
    assert!(w.core.work_review_waits(None).is_empty());
}

#[tokio::test]
async fn turning_the_limit_off_releases_held_work() {
    let w = world().await;
    w.set_limit(Some(1)).await;
    let ada = w.employee("Ada").await;
    w.in_review("Handed in", ada).await;
    let bob = w.employee("Bob").await;
    let t = w.task("New work", bob).await;
    assert!(w.core.start_task_work(t).await.is_err());
    assert_eq!(w.core.work_review_waits(None).len(), 1);

    w.mock.push(MockStep::Text("Done.".into()));
    w.set_limit(None).await;
    w.until_status(t, TaskStatus::Completed).await;
    assert!(w.core.work_review_waits(None).is_empty());
}

#[tokio::test]
async fn a_limit_outside_one_to_fifty_is_refused() {
    let w = world().await;
    for bad in [0, 51] {
        let mut policy = w.core.org.get_company(w.company).await.unwrap().policy;
        policy.review_backlog_limit = Some(bad);
        let r = w
            .core
            .org
            .update_company(
                w.company,
                CompanyPatch {
                    policy: Some(policy),
                    ..Default::default()
                },
            )
            .await;
        assert!(r.is_err(), "{bad} was accepted");
    }
}

#[tokio::test]
async fn work_under_way_continues_although_the_queue_is_full() {
    let w = world().await;
    let ada = w.employee("Ada").await;
    std::fs::write(
        w.dir.path().join(w.company.to_string()).join("old.txt"),
        "x",
    )
    .unwrap();
    // The run asks to delete a file: its call waits in the review inbox.
    w.mock
        .push(tool_call("fs_delete", json!({"path": "old.txt"})))
        .push(MockStep::Text("Removed it.".into()));
    let t = w.task("Tidy the folder", ada).await;
    w.core.start_task_work(t).await.unwrap();
    assert!(w.core.wait_for_idle(WAIT).await);
    let pending = w.core.approvals_pending(Some(w.company)).await.unwrap();
    assert_eq!(pending.len(), 1, "the delete waits for approval");

    // Two more items: the queue is over the limit while the run waits.
    let bob = w.employee("Bob").await;
    w.in_review("Handed in 1", bob).await;
    w.in_review("Handed in 2", bob).await;
    w.set_limit(Some(2)).await;
    assert_eq!(w.core.review_inbox_count(w.company).await.unwrap(), 3);

    // Approving resumes the waiting run; the queue is still at the limit
    // (2), but the run is not new work, so it is not held.
    let outcome = w
        .core
        .approve_tool_call(&w.owner, pending[0].request.id, None)
        .await
        .unwrap();
    assert_eq!(outcome.request.status, ApprovalStatus::Executed);
    w.until_status(t, TaskStatus::Completed).await;
    assert!(w.core.work_review_waits(None).is_empty());
}
