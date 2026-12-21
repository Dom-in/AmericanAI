//! A Stop in the moments no run can show it: before the run is made, and
//! while the worker is ending.

use super::*;
use aai_gateway::NewAccount;
use aai_org::{NewCompany, NewEmployee, RoleKind};
use aai_tasks::NewTask;

const WAIT: Duration = Duration::from_secs(20);

struct World {
    core: AppCore,
    mock: MockProvider,
    company: CompanyId,
    task: TaskId,
    owner: aai_security::Actor,
    _dir: tempfile::TempDir,
}

async fn world() -> World {
    let dir = tempfile::tempdir().unwrap();
    let core = AppCore::open_in_memory_at(dir.path()).await.unwrap();
    let authority = core.security.take_session_authority().unwrap();
    authority.bootstrap_owner("Owner", None).await.unwrap();
    let (session, _token) = authority.start_unlocked_session().await.unwrap();
    let mock = MockProvider::new(&["m"]);
    let account = core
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
        .install_provider(account.id, Arc::new(mock.clone()));
    core.gateway.discover_models(account.id).await.unwrap();
    let company = core.org.create_company(NewCompany::named("Studio")).await;
    let company = company.unwrap().id;
    let ada = NewEmployee::new(company, "Ada", "Writer", RoleKind::Specialist);
    let ada = core.org.hire_employee(ada).await.unwrap().id;
    let mut new = NewTask::new(company, "Write the notes");
    new.status = Some(TaskStatus::Ready);
    let task = core.owner_tasks().create_task(new).await.unwrap().id;
    core.owner_tasks().assign(task, ada).await.unwrap();
    World {
        core,
        mock,
        company,
        task,
        owner: session.actor(),
        _dir: dir,
    }
}

impl World {
    /// The task's worker as a start leaves it, before it has done anything:
    /// there is no run yet.
    async fn registered(&self) -> WorkerGuard {
        let t = self.core.tasks.get_task(self.task).await.unwrap();
        let work = ActiveWork {
            task_id: t.id,
            task_title: t.title,
            company_id: t.company,
            employee_id: t.assignee,
            started_at: aai_core::now(),
            stop_requested: false,
        };
        self.core.work.lock().running.insert(t.id, work);
        WorkerGuard {
            state: self.core.work.clone(),
            task: t.id,
            ended: false,
        }
    }

    async fn runs(&self) -> Vec<Run> {
        self.core
            .engine
            .store()
            .list_for_task(self.task)
            .await
            .unwrap()
    }

    /// Start it like the owner does and let it finish.
    async fn finishes_now(&self) {
        self.mock.push(MockStep::Text("Done.".into()));
        self.core.start_task_work(self.task).await.unwrap();
        assert!(self.core.wait_for_idle(WAIT).await, "work did not settle");
        let t = self.core.tasks.get_task(self.task).await.unwrap();
        assert_eq!(t.status, TaskStatus::Completed, "{:?}", self.runs().await);
    }
}

/// S217: the run made after the Stop stops before its first step.
#[tokio::test]
async fn stopping_a_company_stops_work_whose_run_does_not_exist_yet() {
    let w = world().await;
    std::mem::forget(w.registered().await);
    assert!(w.runs().await.is_empty());
    w.core.company_work_stop(&w.owner, w.company).await.unwrap();

    w.core.drive(w.task).await;
    let runs = w.runs().await;
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].status, AgentStatus::Paused);
    assert_eq!(
        runs[0].state.status_reason.as_deref(),
        Some(STOPPED_BY_OWNER)
    );
    assert!(w.mock.requests().is_empty(), "no model was asked");
    assert!(!w.core.is_task_running(w.task));

    // Once the company may work again the task goes on: the Stop is used up.
    w.core
        .company_work_start(&w.owner, w.company)
        .await
        .unwrap();
    w.finishes_now().await;
    assert_eq!(w.runs().await.len(), 1);
}

/// The same for the way quitting asks, which waits for the model's answer.
#[tokio::test]
async fn a_stop_that_waits_for_the_step_counts_before_the_run_too() {
    let w = world().await;
    std::mem::forget(w.registered().await);
    assert!(w.core.ask_work_to_stop(w.task, false).await);
    let request = CancellationToken::new();
    w.core.work.track_request(w.task, request.clone());
    assert!(!request.is_cancelled(), "the answer is waited for");
    assert!(w.core.ask_work_to_stop(w.task, true).await);
    assert!(request.is_cancelled());

    w.core.drive(w.task).await;
    assert_eq!(w.runs().await[0].status, AgentStatus::Paused);
    assert!(w.mock.requests().is_empty(), "no model was asked");
    assert!(!w.core.ask_work_to_stop(w.task, true).await, "it is over");
    w.finishes_now().await;
}

/// S216: a Stop pressed while the worker is ending ends with it.
#[tokio::test]
async fn a_stop_while_the_worker_ends_leaves_nothing_for_the_next_start() {
    let w = world().await;
    let ending = w.registered().await;
    w.core.work.track_request(w.task, CancellationToken::new());
    assert!(w.core.ask_work_to_stop(w.task, true).await);
    assert!(ending.finish(), "the worker still learns of it");
    {
        let inner = w.core.work.lock();
        assert!(inner.running.is_empty());
        assert!(inner.cut.is_empty());
        assert!(inner.requests.is_empty());
    }
    w.finishes_now().await;
    assert_eq!(w.runs().await.len(), 1, "it was not paused in between");
}
