//! v0.1.1 wiring: desktop toasts (aai-notify) against a real AppCore with
//! an in-memory database.

use aai_app::AppCore;
use aai_app::desktop_notify::{DesktopNotifier, focus_link};
use aai_core::id::{CompanyId, EmployeeId};
use aai_gateway::*;
use aai_notify::{Candidate, Decision, MemorySink, NotifyKind, Screen};
use aai_org::{NewCompany, NewEmployee, RoleKind};
use aai_tasks::{NewTask, TaskStatus};
use serde_json::json;
use std::sync::Arc;
use std::time::Duration;

struct World {
    core: AppCore,
    mock: MockProvider,
    company: CompanyId,
    dir: tempfile::TempDir,
}

async fn world() -> World {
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
    core.gateway
        .install_provider(acc.id, Arc::new(mock.clone()));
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

impl World {
    /// An employee's `fs_delete` held for the owner; returns its approval id.
    async fn held_delete(&self) {
        let mut e = NewEmployee::new(self.company, "Ada", "Developer", RoleKind::Specialist);
        e.profile.tool_permissions = vec!["fs.read".into(), "fs.write".into()];
        let ada: EmployeeId = self.core.org.hire_employee(e).await.unwrap().id;
        let ws = self.dir.path().join(self.company.to_string());
        std::fs::create_dir_all(&ws).unwrap();
        std::fs::write(ws.join("old.txt"), "stale").unwrap();
        self.mock
            .push(call("fs_delete", json!({"path": "old.txt"})))
            .push(MockStep::Text("Finished.".into()));
        let mut new = NewTask::new(self.company, "Remove the stale file");
        new.status = Some(TaskStatus::Ready);
        let t = self.core.owner_tasks().create_task(new).await.unwrap();
        self.core.owner_tasks().assign(t.id, ada).await.unwrap();
        self.core.start_task_work(t.id).await.unwrap();
        assert!(self.core.wait_for_idle(Duration::from_secs(20)).await);
        let pending = self.core.approvals_pending(None).await.unwrap();
        assert_eq!(pending.len(), 1);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn toasts_follow_preferences_focus_and_held_calls() {
    let w = world().await;
    let sink = Arc::new(MemorySink::new());
    let notifier = DesktopNotifier::open(w.core.db.clone(), sink.clone()).await;
    assert!(notifier.prefs().await.unwrap().enabled);

    let stop = Candidate::new(NotifyKind::EmergencyStop, "estop", "Emergency stop engaged");
    assert!(matches!(notifier.offer(stop), Decision::Show(_)));
    assert_eq!(sink.snapshot().unwrap().toasts.len(), 1);

    // Looking at the review queue: a held call there does not toast.
    notifier.set_window_focused(true);
    notifier.set_open(focus_link("reviews", None));
    w.held_delete().await;
    notifier.refresh(&w.core).await;
    assert_eq!(sink.snapshot().unwrap().toasts.len(), 1);
    assert_eq!(sink.snapshot().unwrap().badges.last().unwrap().count, 1);

    // Elsewhere, a new held item toasts.
    notifier.set_open(focus_link("home", None));
    let review = Candidate::new(NotifyKind::ToolApproval, "other", "fs_delete");
    assert!(matches!(notifier.offer(review), Decision::Show(_)));
    assert!(focus_link("nowhere", None).is_none());
    assert_eq!(
        focus_link("task", Some("../x")).unwrap().screen,
        Screen::Task
    );
    assert_eq!(focus_link("task", Some("../x")).unwrap().id, None);

    // Turned off: nothing more, and the choice is stored.
    let mut prefs = notifier.prefs().await.unwrap();
    prefs.enabled = false;
    notifier.set_prefs(Some(prefs)).await.unwrap();
    let again = Candidate::new(NotifyKind::EmergencyStop, "estop2", "x");
    assert!(matches!(notifier.offer(again), Decision::Dropped(_)));
    assert!(!notifier.prefs().await.unwrap().enabled);
    // Reset brings the defaults back.
    assert!(notifier.set_prefs(None).await.unwrap().enabled);
}

#[tokio::test(flavor = "multi_thread")]
async fn unreadable_stored_preferences_are_an_error_and_keep_toasts_off() {
    let w = world().await;
    w.core
        .db
        .settings()
        .set(aai_notify::PREFS_KEY, &json!({"enabled": "yes"}))
        .await
        .unwrap();
    let sink = Arc::new(MemorySink::new());
    let notifier = DesktopNotifier::open(w.core.db.clone(), sink.clone()).await;
    assert!(notifier.prefs().await.is_err());
    let stop = Candidate::new(NotifyKind::EmergencyStop, "estop", "x");
    assert!(matches!(notifier.offer(stop), Decision::Dropped(_)));
    assert!(notifier.set_prefs(None).await.is_ok());
    assert!(notifier.prefs().await.is_ok());
}

#[test]
fn only_a_reminder_of_a_held_automation_comes_from_the_event() {
    let held = |reminders: u32| {
        aai_core::Event::new(
            aai_core::EventKind::WorkflowNeedsApproval,
            "",
            json!({"workflow_run_id": "g1", "workflow_name": "Weekly post", "reminders": reminders}),
        )
    };
    assert!(aai_app::desktop_notify::reminder_candidate(&held(0)).is_none());
    let c = aai_app::desktop_notify::reminder_candidate(&held(1)).unwrap();
    assert_eq!(
        (c.kind, c.subject_id.as_str(), c.title.as_str()),
        (NotifyKind::AutomationApproval, "g1", "Weekly post")
    );
}
