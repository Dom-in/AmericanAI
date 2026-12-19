//! Wake rules and the quiet-run indicator in the real work loop
//! (CR-15, CR-13; `crates/aai-org/PAUSE_WIRING.md` §2-3).

use aai_app::AppCore;
use aai_core::id::{AccountId, CompanyId, EmployeeId, TaskId};
use aai_gateway::*;
use aai_org::{NewCompany, NewEmployee, PauseScope, QuietLevel, RoleKind, WakeRules};
use aai_tasks::{NewTask, TaskStatus};
use async_trait::async_trait;
use chrono::Duration as Minutes;
use std::sync::Arc;
use std::time::Duration;

const WAIT: Duration = Duration::from_secs(20);

/// Answers after a delay, so work is still running while the test looks at it.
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
    account: AccountId,
    company: CompanyId,
    owner: aai_security::Actor,
    _dir: tempfile::TempDir,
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
    let authority = core.security.take_session_authority().unwrap();
    authority.bootstrap_owner("Owner", None).await.unwrap();
    let (session, _token) = authority.start_unlocked_session().await.unwrap();
    World {
        owner: session.actor(),
        core,
        mock,
        account: acc.id,
        company,
        _dir: dir,
    }
}

impl World {
    async fn employee(&self, name: &str) -> EmployeeId {
        let e = NewEmployee::new(self.company, name, "Developer", RoleKind::Specialist);
        self.core.org.hire_employee(e).await.unwrap().id
    }

    async fn task(&self, title: &str, who: EmployeeId) -> TaskId {
        let mut new = NewTask::new(self.company, title);
        new.status = Some(TaskStatus::Ready);
        let t = self.core.owner_tasks().create_task(new).await.unwrap();
        self.core.owner_tasks().assign(t.id, who).await.unwrap();
        t.id
    }

    async fn status(&self, task: TaskId) -> TaskStatus {
        self.core.tasks.get_task(task).await.unwrap().status
    }

    async fn rules(&self, who: EmployeeId, rules: WakeRules) {
        self.core
            .org
            .set_wake_rules(who, rules, &self.owner)
            .await
            .unwrap();
    }

    async fn idle(&self) {
        assert!(self.core.wait_for_idle(WAIT).await, "work did not settle");
    }
}

#[tokio::test]
async fn wake_rules_allow_parallel_work_and_quiet_levels_only_report() {
    let w = world().await;
    let ada = w.employee("Ada").await;
    let first = w.task("First", ada).await;
    let second = w.task("Second", ada).await;
    let inner = MockProvider::new(&["m"]);
    inner
        .push(MockStep::Text("First done.".into()))
        .push(MockStep::Text("Second done.".into()));
    w.core.gateway.install_provider(
        w.account,
        Arc::new(Slow {
            inner,
            delay: Duration::from_millis(1500),
        }),
    );
    w.rules(
        ada,
        WakeRules {
            max_concurrent_runs: 2,
            ..WakeRules::default()
        },
    )
    .await;

    w.core.start_task_work(first).await.unwrap();
    w.core.start_task_work(second).await.unwrap();

    let now = aai_core::now();
    let fresh = w.core.quiet_runs(w.company, now).await.unwrap();
    assert_eq!(fresh.runs.len(), 2);
    assert!(fresh.runs.iter().all(|r| r.level == QuietLevel::Normal));
    let later = w
        .core
        .quiet_runs(w.company, now + Minutes::minutes(20))
        .await
        .unwrap();
    assert!(later.runs.iter().all(|r| r.level == QuietLevel::Red));
    assert_eq!(later.thresholds.red_minutes, 15);
    // Display only: a red level stops nothing.
    assert!(w.core.is_task_running(first) && w.core.is_task_running(second));

    w.idle().await;
    assert_eq!(w.status(first).await, TaskStatus::Completed);
    assert_eq!(w.status(second).await, TaskStatus::Completed);
    assert!(
        w.core
            .quiet_runs(w.company, now)
            .await
            .unwrap()
            .runs
            .is_empty()
    );
}

#[tokio::test]
async fn the_wake_timer_is_off_by_default_rests_between_runs_and_respects_pauses() {
    let w = world().await;
    let ada = w.employee("Ada").await;
    let first = w.task("First", ada).await;
    let t0 = aai_core::now();

    let off = w.core.wake_pass(t0).await.unwrap();
    assert!(off.started.is_empty() && off.deferred.is_empty());
    assert_eq!(w.status(first).await, TaskStatus::Assigned);

    w.rules(
        ada,
        WakeRules {
            timer_enabled: true,
            timer_interval_minutes: 5,
            cooldown_seconds: 3600,
            max_concurrent_runs: 1,
        },
    )
    .await;
    w.mock.push(MockStep::Text("First done.".into()));
    assert_eq!(w.core.wake_pass(t0).await.unwrap().started, vec![first]);
    w.idle().await;
    assert_eq!(w.status(first).await, TaskStatus::Completed);

    let second = w.task("Second", ada).await;
    let early = w.core.wake_pass(t0 + Minutes::minutes(1)).await.unwrap();
    assert!(
        early.started.is_empty() && early.deferred.is_empty(),
        "not due yet"
    );
    let resting = w.core.wake_pass(t0 + Minutes::minutes(6)).await.unwrap();
    assert!(resting.started.is_empty());
    assert_eq!(resting.deferred.len(), 1);
    assert!(resting.deferred[0].1.contains("resting"), "{resting:?}");
    assert_eq!(
        w.status(second).await,
        TaskStatus::Assigned,
        "deferred, not dropped"
    );

    w.mock.push(MockStep::Text("Second done.".into()));
    let rested = w.core.wake_pass(t0 + Minutes::hours(2)).await.unwrap();
    assert_eq!(rested.started, vec![second]);
    w.idle().await;
    assert_eq!(w.status(second).await, TaskStatus::Completed);

    let third = w.task("Third", ada).await;
    w.core
        .pause_work(PauseScope::Employee(ada), "On holiday", &w.owner)
        .await
        .unwrap();
    let held = w.core.wake_pass(t0 + Minutes::hours(4)).await.unwrap();
    assert!(held.started.is_empty());
    assert!(held.deferred[0].1.contains("held"), "{held:?}");
    assert_eq!(w.status(third).await, TaskStatus::Assigned);
}
