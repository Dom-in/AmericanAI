//! v0.1.1 wiring: desktop toasts (aai-notify) against a real AppCore with
//! an in-memory database.

use aai_app::AppCore;
use aai_app::desktop_notify::{DesktopNotifier, focus_link, spend_warning_candidate};
use aai_core::id::{CompanyId, EmployeeId};
use aai_gateway::*;
use aai_notify::{Candidate, Decision, FocusMode, MemorySink, NotifyKind, Screen, ToastPurpose};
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

#[tokio::test(flavor = "multi_thread")]
async fn a_stale_approval_is_reminded_about_and_stays_pending() {
    let w = world().await;
    let sink = Arc::new(MemorySink::new());
    let notifier = DesktopNotifier::open(w.core.db.clone(), sink.clone()).await;
    w.held_delete().await;
    // The held call was made five hours ago.
    let five_hours_ago = chrono::Utc::now() - chrono::Duration::hours(5);
    aai_storage::sqlx::query("UPDATE tool_approvals SET created_at = ? WHERE status = 'pending'")
        .bind(five_hours_ago)
        .execute(w.core.db.pool())
        .await
        .unwrap();

    notifier.refresh(&w.core).await;
    // One toast: the reminder, not also a plain "approval needed".
    let toasts = sink.snapshot().unwrap().toasts;
    assert_eq!(toasts.len(), 1, "{toasts:?}");
    let reminders: Vec<_> = toasts
        .iter()
        .filter(|t| t.purpose == ToastPurpose::Reminder)
        .collect();
    assert_eq!(reminders.len(), 1, "{toasts:?}");
    assert!(reminders[0].title.starts_with("Still waiting"));
    assert!(
        reminders[0].body.contains("waiting 5 h"),
        "{}",
        reminders[0].body
    );

    // A second pass in the same interval does not remind again, and the
    // reminder decided nothing: the call is still waiting for the owner.
    notifier.refresh(&w.core).await;
    assert_eq!(sink.snapshot().unwrap().toasts.len(), 1);
    let pending = w.core.approvals_pending(None).await.unwrap();
    assert_eq!(pending.len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn digest_mode_batches_finished_work_and_keeps_approvals_immediate() {
    let w = world().await;
    let sink = Arc::new(MemorySink::new());
    let notifier = DesktopNotifier::open(w.core.db.clone(), sink.clone()).await;
    let mut prefs = notifier.prefs().await.unwrap();
    prefs.focus = FocusMode::Digest;
    prefs.digest_every_mins = 15;
    notifier.set_prefs(Some(prefs)).await.unwrap();
    assert_eq!(notifier.prefs().await.unwrap().focus, FocusMode::Digest);

    for id in ["t1", "t2"] {
        let done = Candidate::new(NotifyKind::TaskCompleted, id, "Docs");
        assert!(matches!(notifier.offer(done), Decision::Held(_)));
    }
    let approval = Candidate::new(NotifyKind::ToolApproval, "a1", "fs_delete");
    assert!(matches!(notifier.offer(approval), Decision::Show(_)));
    let status = notifier.digest_status();
    assert_eq!(status.pending, 2);
    assert_eq!(status.every_mins, 15);
    assert_eq!(sink.snapshot().unwrap().toasts.len(), 1);

    assert!(notifier.digest_now());
    let toasts = sink.snapshot().unwrap().toasts;
    assert_eq!(toasts.len(), 2);
    assert_eq!(toasts[1].purpose, ToastPurpose::Digest);
    assert_eq!(toasts[1].body, "2 tasks completed");
    assert!(!notifier.digest_now(), "nothing left");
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

#[tokio::test(flavor = "multi_thread")]
async fn spend_warnings_toast_once_per_threshold() {
    use aai_budget::{Limit, Money, Period, Scope};
    let w = world().await;
    let sink = Arc::new(MemorySink::new());
    let notifier = DesktopNotifier::open(w.core.db.clone(), sink.clone()).await;
    let authority = w.core.security.take_session_authority().unwrap();
    if authority.needs_bootstrap().await.unwrap() {
        authority.bootstrap_owner("Owner", None).await.unwrap();
    }
    let owner = authority.start_unlocked_session().await.unwrap().0.actor();
    let limit = Limit::Money {
        amount: Money::usd_cents(10_000).unwrap(),
    };
    w.core
        .budget
        .set_cap(Scope::company(w.company), Period::Monthly, limit, &owner)
        .await
        .unwrap();
    let ada: EmployeeId = w
        .core
        .org
        .hire_employee(NewEmployee::new(
            w.company,
            "Ada",
            "Developer",
            RoleKind::Specialist,
        ))
        .await
        .unwrap()
        .id;
    let spend = |id: &'static str, cost: f64| {
        sqlx::query(
            "INSERT INTO model_usage (id, at, account_id, model_id, employee_id, purpose,
                input_tokens, output_tokens, cost_usd, latency_ms, success)
             VALUES (?, ?, 'acct', 'm', ?, 'test', 10, 10, ?, 1, 1)",
        )
        .bind(id)
        .bind(aai_storage::ts(aai_core::now()))
        .bind(ada.to_string())
        .bind(cost)
        .execute(w.core.db.pool())
    };

    // The toast for a warning: a budget alert that opens the budget page.
    spend("u1", 72.0).await.unwrap();
    let shown = w.core.budget.spend_warnings(w.company).await.unwrap();
    assert_eq!(shown.len(), 1);
    let c = spend_warning_candidate(&shown[0]);
    assert_eq!(c.kind, NotifyKind::BudgetIncident);
    assert!(c.title.contains("72% used"), "{}", c.title);
    assert_eq!(c.link().screen, Screen::Budget);

    // The notifier's poll takes each warning once (whether it toasts at
    // once or is held for quiet hours is the policy's business).
    notifier.refresh(&w.core).await;
    assert!(
        w.core
            .budget
            .spend_warnings_to_notify()
            .await
            .unwrap()
            .is_empty()
    );
    // The notice in the app stays until somebody closes it.
    assert_eq!(
        w.core.budget.spend_warnings(w.company).await.unwrap().len(),
        1
    );

    // 85% is a new warning: taken by the next poll, then quiet again.
    spend("u2", 14.0).await.unwrap();
    notifier.refresh(&w.core).await;
    assert!(
        w.core
            .budget
            .spend_warnings_to_notify()
            .await
            .unwrap()
            .is_empty()
    );
    let shown = w.core.budget.spend_warnings(w.company).await.unwrap();
    assert_eq!((shown[0].threshold, shown[0].known_pct), (85, 86));
    assert!(
        sink.snapshot()
            .unwrap()
            .toasts
            .iter()
            .all(|t| t.title != "Budget limit hit")
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn sound_follows_the_switch_and_the_owner_can_test_it() {
    let w = world().await;
    let sink = Arc::new(MemorySink::new());
    let notifier = DesktopNotifier::open(w.core.db.clone(), sink.clone()).await;
    let sounds = || -> Vec<bool> {
        let shown = sink.snapshot().unwrap().toasts;
        shown.iter().map(|t| t.sound).collect()
    };
    // Two at once: one sound.
    for id in ["a", "b"] {
        notifier.offer(Candidate::new(NotifyKind::EmergencyStop, id, "Stopped"));
    }
    assert_eq!(sounds(), [true, false]);
    // The test sounds at once, and says that it did.
    assert!(notifier.test("Test", "This is a test").unwrap());
    let shown = sink.snapshot().unwrap().toasts;
    assert_eq!(shown[2].purpose, ToastPurpose::Test);
    assert_eq!(shown[2].title, "Test");

    let mut prefs = notifier.prefs().await.unwrap();
    prefs.sound = false;
    notifier.set_prefs(Some(prefs.clone())).await.unwrap();
    assert!(!notifier.test("Test", "This is a test").unwrap());
    assert_eq!(sounds(), [true, false, true, false]);
    // The choice survives a restart.
    let again = DesktopNotifier::open(w.core.db.clone(), sink.clone()).await;
    assert!(!again.test("Test", "").unwrap());

    prefs.enabled = false;
    notifier.set_prefs(Some(prefs)).await.unwrap();
    assert!(notifier.test("Test", "").is_err(), "nothing is shown");
    assert_eq!(sounds().len(), 5);

    let broken = Arc::new(MemorySink::failing("no toasts here"));
    let notifier = DesktopNotifier::open(w.core.db.clone(), broken).await;
    notifier.set_prefs(None).await.unwrap();
    assert!(notifier.test("Test", "").is_err(), "a failure is told");
}
