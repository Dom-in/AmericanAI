//! Overlap detection for parallel tasks (FG-10), end to end against a mock
//! provider: the start-time decision, the board's notices, and the file
//! leases checked on every write.

use aai_app::AppCore;
use aai_app::overlap::OverlapKind;
use aai_core::OverlapMode;
use aai_core::id::{CompanyId, EmployeeId, TaskId};
use aai_gateway::*;
use aai_org::{CompanyPatch, NewCompany, NewEmployee, RoleKind};
use aai_runtime::trailing_progress;
use aai_tasks::overlap::{OverlapNotice, OverlapNotices, WorkLeases};
use aai_tasks::{NewTask, TaskStatus};
use async_trait::async_trait;
use serde_json::json;
use std::sync::Arc;
use std::time::Duration;

const WAIT: Duration = Duration::from_secs(20);

/// A provider that waits before answering, so a run stays under way a while.
struct Slow {
    inner: MockProvider,
    delay: Duration,
}

#[async_trait]
impl ModelProvider for Slow {
    async fn list_models(&self) -> ProviderResult<Vec<ModelInfo>> {
        self.inner.list_models().await
    }
    async fn chat(&self, req: &ChatRequest) -> ProviderResult<ChatResponse> {
        tokio::time::sleep(self.delay).await;
        self.inner.chat(req).await
    }
    async fn chat_stream(&self, req: &ChatRequest) -> ProviderResult<EventStream> {
        self.inner.chat_stream(req).await
    }
}

struct World {
    core: AppCore,
    mock: MockProvider,
    company: CompanyId,
    dir: tempfile::TempDir,
}

async fn world(delay: Duration) -> World {
    let dir = tempfile::tempdir().unwrap();
    let core = AppCore::open_in_memory_at(dir.path()).await.unwrap();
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
    core.gateway.install_provider(
        acc.id,
        Arc::new(Slow {
            inner: mock.clone(),
            delay,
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
        mock,
        company,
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

    fn workspace(&self) -> std::path::PathBuf {
        self.dir.path().join(self.company.to_string())
    }

    async fn status(&self, task: TaskId) -> TaskStatus {
        self.core.tasks.get_task(task).await.unwrap().status
    }

    async fn set_mode(&self, mode: OverlapMode) {
        let mut policy = self
            .core
            .org
            .get_company(self.company)
            .await
            .unwrap()
            .policy;
        policy.parallel_overlap = mode;
        let patch = CompanyPatch {
            policy: Some(policy),
            ..Default::default()
        };
        self.core
            .org
            .update_company(self.company, patch)
            .await
            .unwrap();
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

    /// The result of the tool call in the model's latest request.
    fn last_tool_result(&self) -> (String, bool) {
        let request = self.mock.requests().last().cloned().expect("asked");
        let transcript =
            &request.messages[..request.messages.len() - trailing_progress(&request.messages)];
        transcript
            .last()
            .expect("a message")
            .content
            .iter()
            .find_map(|p| match p {
                ContentPart::ToolResult {
                    content, is_error, ..
                } => Some((content.clone(), *is_error)),
                _ => None,
            })
            .expect("a tool result")
    }
}

fn call(name: &str, args: serde_json::Value) -> MockStep {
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
async fn by_default_a_task_sharing_files_waits_and_runs_after_the_other() {
    let w = world(Duration::from_millis(800)).await;
    let (ada, bob) = (w.employee("Ada").await, w.employee("Bob").await);
    w.mock
        .push(MockStep::Text("Pool fixed.".into()))
        .push(MockStep::Text("Faster now.".into()));
    let a = w.task("Fix the pool in src/db.rs", ada).await;
    let b = w.task("Speed up src/db.rs queries", bob).await;

    w.core.start_task_work(a).await.unwrap();
    let held = w.core.start_task_work(b).await.unwrap_err();
    assert!(
        held.is_refused_for(aai_core::RefusalCode::TaskOverlaps)
            && held.to_string().contains("src/db.rs")
            && held.to_string().contains("Fix the pool"),
        "{held}"
    );
    assert!(!w.core.is_task_running(b));

    // The board shows why B waits.
    let notices = w.core.work_overlaps(w.company).await.unwrap();
    let n = notices
        .iter()
        .find(|n| n.task_id == b)
        .expect("a notice for B");
    assert_eq!((n.kind, n.other_task_id), (OverlapKind::Held, a));
    assert_eq!(n.files, vec!["src/db.rs"]);
    assert!(n.reason.contains("Fix the pool"), "{}", n.reason);

    // A finishes, gives up its leases, and B is started for it.
    w.until_status(a, TaskStatus::Completed).await;
    w.until_status(b, TaskStatus::Completed).await;
    assert!(w.core.wait_for_idle(WAIT).await);
    let leases = WorkLeases::new(&w.core.db);
    assert!(
        leases
            .live(w.company, chrono::Utc::now())
            .await
            .unwrap()
            .is_empty()
    );
    assert!(w.core.work_overlaps(w.company).await.unwrap().is_empty());
}

#[tokio::test]
async fn in_warn_mode_both_run_and_the_board_says_they_overlap() {
    let w = world(Duration::from_millis(800)).await;
    w.set_mode(OverlapMode::Warn).await;
    let (ada, bob) = (w.employee("Ada").await, w.employee("Bob").await);
    w.mock
        .push(MockStep::Text("One.".into()))
        .push(MockStep::Text("Two.".into()));
    let a = w.task("Fix the pool in src/db.rs", ada).await;
    let b = w.task("Speed up src/db.rs queries", bob).await;
    w.core.start_task_work(a).await.unwrap();
    w.core.start_task_work(b).await.unwrap();
    let notices = w.core.work_overlaps(w.company).await.unwrap();
    assert!(
        notices
            .iter()
            .any(|n| n.task_id == b && n.other_task_id == a && n.kind == OverlapKind::Warned),
        "{notices:?}"
    );
    // Both are under way, so each shows the other.
    assert!(
        notices
            .iter()
            .any(|n| n.task_id == a && n.other_task_id == b)
    );
    assert!(w.core.wait_for_idle(WAIT).await);
    assert_eq!(w.status(a).await, TaskStatus::Completed);
    assert_eq!(w.status(b).await, TaskStatus::Completed);
}

#[tokio::test]
async fn a_write_to_a_file_another_task_holds_is_held_not_made() {
    let w = world(Duration::ZERO).await;
    let (ada, bob) = (w.employee("Ada").await, w.employee("Bob").await);
    std::fs::create_dir_all(w.workspace()).unwrap();
    std::fs::write(w.workspace().join("notes.md"), "Ada's work").unwrap();
    let a = w.task("Write the notes", ada).await;
    WorkLeases::new(&w.core.db)
        .lease_written(w.company, a, None, &["notes.md".into()], chrono::Utc::now())
        .await
        .unwrap();

    w.mock
        .push(call(
            "fs_write",
            json!({"path": "notes.md", "content": "Bob's"}),
        ))
        .push(MockStep::Text("Done.".into()));
    let b = w.task("Tidy the readme", bob).await;
    let mut events = w.core.bus.subscribe();
    w.core.start_task_work(b).await.unwrap();
    assert!(w.core.wait_for_idle(WAIT).await);

    let (content, is_error) = w.last_tool_result();
    assert!(
        is_error && content.contains("lease_held") && content.contains("Write the notes"),
        "{content}"
    );
    assert_eq!(
        std::fs::read_to_string(w.workspace().join("notes.md")).unwrap(),
        "Ada's work"
    );
    // The collision was reported. (B has ended, so the board no longer lists it.)
    let mut reported = false;
    while let Ok(e) = events.try_recv() {
        reported |= e.payload["change"] == "overlap_write" && e.payload["task_id"] == json!(b);
    }
    assert!(reported, "no overlap_write event for B");
    // The worker deregisters a moment before it clears its notices.
    let deadline = tokio::time::Instant::now() + WAIT;
    while !w.core.work_overlaps(w.company).await.unwrap().is_empty() {
        assert!(tokio::time::Instant::now() < deadline, "B's notices stayed");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

#[tokio::test]
async fn in_warn_mode_a_write_runs_with_a_warning_but_a_delete_never_does() {
    let w = world(Duration::ZERO).await;
    w.set_mode(OverlapMode::Warn).await;
    let (ada, bob) = (w.employee("Ada").await, w.employee("Bob").await);
    std::fs::create_dir_all(w.workspace()).unwrap();
    std::fs::write(w.workspace().join("notes.md"), "Ada's work").unwrap();
    std::fs::write(w.workspace().join("plan.md"), "Ada's plan").unwrap();
    let a = w.task("Write the notes", ada).await;
    WorkLeases::new(&w.core.db)
        .lease_written(
            w.company,
            a,
            None,
            &["notes.md".into(), "plan.md".into()],
            chrono::Utc::now(),
        )
        .await
        .unwrap();

    w.mock
        .push(call(
            "fs_write",
            json!({"path": "notes.md", "content": "Bob's"}),
        ))
        .push(MockStep::Text("Done.".into()));
    let b = w.task("Tidy the readme", bob).await;
    w.core.start_task_work(b).await.unwrap();
    assert!(w.core.wait_for_idle(WAIT).await);
    let (content, is_error) = w.last_tool_result();
    assert!(
        !is_error && content.starts_with("WARNING [lease_overlap]"),
        "{content}"
    );
    assert_eq!(
        std::fs::read_to_string(w.workspace().join("notes.md")).unwrap(),
        "Bob's"
    );

    // Deleting another task's file is refused whatever the setting, before
    // it could even be put to a person for approval.
    w.mock
        .push(call("fs_delete", json!({"path": "plan.md"})))
        .push(MockStep::Text("Done.".into()));
    let c = w.task("Clean up", bob).await;
    w.core.start_task_work(c).await.unwrap();
    assert!(w.core.wait_for_idle(WAIT).await);
    let (content, is_error) = w.last_tool_result();
    assert!(
        is_error && content.contains("never deletes or moves"),
        "{content}"
    );
    assert!(w.workspace().join("plan.md").exists());
    assert!(
        w.core
            .approvals_pending(Some(w.company))
            .await
            .unwrap()
            .is_empty()
    );
}

/// B waits for a task that has ended, and nobody started B: what is left when
/// the database was locked at the end of A.
async fn missed_waiter(w: &World, who: EmployeeId) -> (TaskId, TaskId) {
    let a = w.task("Fix the pool in src/db.rs", who).await;
    w.core.start_task_work(a).await.unwrap();
    w.until_status(a, TaskStatus::Completed).await;
    assert!(w.core.wait_for_idle(WAIT).await);
    let b = w.task("Speed up src/db.rs queries", who).await;
    let held = OverlapNotice {
        company_id: w.company,
        task_id: b,
        other_task_id: a,
        other_title: "Fix the pool in src/db.rs".into(),
        kind: OverlapKind::Held,
        files: vec!["src/db.rs".into()],
        modules: vec![],
        reason: "Waits for it. It starts when that work ends.".into(),
        at: aai_core::now(),
    };
    OverlapNotices::new(&w.core.db)
        .set_start(b, &[held])
        .await
        .unwrap();
    (a, b)
}

#[tokio::test]
async fn a_waiter_that_was_missed_is_started_by_the_next_look() {
    let w = world(Duration::from_millis(300)).await;
    let ada = w.employee("Ada").await;
    let (_, b) = missed_waiter(&w, ada).await;

    // Ada is busy: B keeps its place and says so.
    let c = w.task("Write the news", ada).await;
    w.core.start_task_work(c).await.unwrap();
    assert!(w.core.start_ended_overlap_waits().await.unwrap().is_empty());
    let board = w.core.work_overlaps(w.company).await.unwrap();
    assert_eq!((board.len(), board[0].kind), (1, OverlapKind::Held));
    assert!(board[0].reason.contains("has ended"), "{}", board[0].reason);

    assert!(w.core.wait_for_idle(WAIT).await);
    assert_eq!(w.core.start_ended_overlap_waits().await.unwrap(), vec![b]);
    w.until_status(b, TaskStatus::Completed).await;
    assert!(w.core.work_overlaps(w.company).await.unwrap().is_empty());
    assert!(w.core.start_ended_overlap_waits().await.unwrap().is_empty());
}

#[tokio::test]
async fn after_a_stop_a_waiter_is_for_the_owner_to_start_and_the_board_says_so() {
    let w = world(Duration::from_millis(1)).await;
    let ada = w.employee("Ada").await;
    let (_, b) = missed_waiter(&w, ada).await;
    let shown = async || w.core.work_overlaps(w.company).await.unwrap()[0].kind;

    w.core.set_emergency_stop(true).await.unwrap();
    assert!(w.core.start_ended_overlap_waits().await.unwrap().is_empty());
    assert_eq!(shown().await, OverlapKind::OwnerStart);
    w.core.set_emergency_stop(false).await.unwrap();
    assert!(w.core.start_ended_overlap_waits().await.unwrap().is_empty());
    assert_eq!(shown().await, OverlapKind::OwnerStart);
    assert!(!w.core.is_task_running(b));

    w.core.start_task_work(b).await.unwrap();
    w.until_status(b, TaskStatus::Completed).await;
    assert!(w.core.work_overlaps(w.company).await.unwrap().is_empty());
}
