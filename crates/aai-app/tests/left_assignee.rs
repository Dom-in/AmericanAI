//! B131: a task whose employee is retired or suspended does not start, in
//! whatever way it is asked for; it keeps its place and its history, and goes
//! on once someone else has it or the employee is back.

use aai_app::AppCore;
use aai_app::left_assignee::LeftAssignee;
use aai_automation::{RunStatus, Step, Trigger, WorkflowSpec};
use aai_core::id::{CompanyId, EmployeeId, TaskId};
use aai_core::{ApprovalPolicy, CoreError};
use aai_gateway::*;
use aai_org::{EmploymentStatus, NewCompany, NewEmployee, RoleKind};
use aai_runtime::AgentStatus;
use aai_tasks::{NewTask, Task, TaskStatus};
use serde_json::json;
use std::sync::Arc;
use std::time::Duration;

const WAIT: Duration = Duration::from_secs(20);

struct World {
    core: AppCore,
    mock: MockProvider,
    company: CompanyId,
    owner: aai_security::Actor,
    _dir: tempfile::TempDir,
}

async fn connect(core: &AppCore) -> MockProvider {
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
    mock
}

/// `connected`: with an AI, so that work runs; without, a run waits for one.
async fn world(connected: bool) -> World {
    let dir = tempfile::tempdir().unwrap();
    let core = AppCore::open_in_memory_at(dir.path()).await.unwrap();
    let mock = match connected {
        true => connect(&core).await,
        false => MockProvider::new(&["m"]),
    };
    let mut new = NewCompany::named("Studio");
    new.policy.approval_policy = ApprovalPolicy::AskForHighRisk;
    let company = core.org.create_company(new).await.unwrap().id;
    let authority = core.security.take_session_authority().unwrap();
    authority.bootstrap_owner("Owner", None).await.unwrap();
    let (session, _token) = authority.start_unlocked_session().await.unwrap();
    World {
        owner: session.actor(),
        core,
        mock,
        company,
        _dir: dir,
    }
}

impl World {
    async fn hire(&self, name: &str) -> EmployeeId {
        let mut e = NewEmployee::new(self.company, name, "Developer", RoleKind::Specialist);
        e.profile.tool_permissions = vec!["fs.read".into(), "fs.write".into()];
        self.core.org.hire_employee(e).await.unwrap().id
    }

    async fn new_task(&self) -> TaskId {
        let mut new = NewTask::new(self.company, "Write the notes");
        new.status = Some(TaskStatus::Ready);
        self.core.owner_tasks().create_task(new).await.unwrap().id
    }

    async fn task_of(&self, who: EmployeeId) -> TaskId {
        let id = self.new_task().await;
        self.core.owner_tasks().assign(id, who).await.unwrap();
        id
    }

    async fn task(&self, id: TaskId) -> Task {
        self.core.tasks.get_task(id).await.unwrap()
    }

    async fn suspend(&self, who: EmployeeId) {
        self.core
            .admin_set_employee_status(&self.owner, who, EmploymentStatus::Suspended)
            .await
            .unwrap();
    }

    async fn retire(&self, who: EmployeeId) {
        self.core
            .admin_retire_employee(&self.owner, who)
            .await
            .unwrap();
    }

    async fn idle(&self) {
        assert!(self.core.wait_for_idle(WAIT).await, "work did not settle");
    }
}

fn refused<T: std::fmt::Debug>(r: Result<T, CoreError>, words: &str) {
    match r {
        Err(CoreError::Conflict(m)) => assert_eq!(
            m,
            format!("{words} and cannot start work; assign someone else or bring them back")
        ),
        other => panic!("expected the refusal, got {other:?}"),
    }
}

#[test]
fn the_codes_are_stable() {
    for left in [LeftAssignee::Retired, LeftAssignee::Suspended] {
        assert_eq!(serde_json::to_value(left).unwrap(), left.code());
    }
    assert_eq!(LeftAssignee::Retired.code(), "task_employee_retired");
    assert_eq!(LeftAssignee::Suspended.code(), "task_employee_suspended");
}

#[tokio::test]
async fn the_start_button_is_refused_and_the_task_stays_as_it_was() {
    let w = world(true).await;
    let (ada, ben) = (w.hire("Ada").await, w.hire("Ben").await);
    let (first, second) = (w.task_of(ada).await, w.task_of(ben).await);
    w.suspend(ada).await;
    w.retire(ben).await;
    let before = (w.task(first).await, w.task(second).await);

    refused(w.core.start_task_work(first).await, "Ada is suspended");
    refused(w.core.start_task_work(second).await, "Ben is retired");
    // Nor can they be given a task and started in one go.
    let open = w.new_task().await;
    let untouched = w.task(open).await;
    refused(w.core.assign_and_start(open, ben).await, "Ben is retired");

    assert_eq!((w.task(first).await, w.task(second).await), before);
    assert_eq!(w.task(open).await, untouched);
    assert!(w.mock.requests().is_empty(), "no model was asked");
    let view = w.core.task_view(first).await.unwrap();
    assert_eq!(view.left_assignee, Some(LeftAssignee::Suspended));
    let view = w.core.task_view(second).await.unwrap();
    assert_eq!(view.left_assignee, Some(LeftAssignee::Retired));
    assert!(!view.timeline.is_empty(), "the history is kept");
    assert_eq!(
        w.core.task_view(open).await.unwrap().left_assignee,
        None,
        "nobody has it"
    );
}

#[tokio::test]
async fn starting_the_company_leaves_their_task_and_starts_the_others() {
    let w = world(true).await;
    let (ada, ben) = (w.hire("Ada").await, w.hire("Ben").await);
    let (hers, his) = (w.task_of(ada).await, w.task_of(ben).await);
    w.suspend(ada).await;
    w.mock.push(MockStep::Text("Done.".into()));
    let report = w
        .core
        .company_work_start(&w.owner, w.company)
        .await
        .unwrap();
    assert_eq!(report.started, [his]);
    assert_eq!(report.not_started.len(), 1);
    assert_eq!(report.not_started[0].task_id, hers);
    assert!(report.not_started[0].reason.contains("Ada is suspended"));
    w.idle().await;
}

#[tokio::test]
async fn once_brought_back_the_same_task_starts() {
    let w = world(true).await;
    let ada = w.hire("Ada").await;
    let task = w.task_of(ada).await;
    w.suspend(ada).await;
    refused(w.core.start_task_work(task).await, "Ada is suspended");
    w.core
        .admin_reinstate_employee(&w.owner, ada)
        .await
        .unwrap();
    w.mock.push(MockStep::Text("Done.".into()));
    w.core.start_task_work(task).await.unwrap();
    w.idle().await;
    assert_eq!(w.task(task).await.status, TaskStatus::Completed);
}

/// A run waiting for an AI is taken up again by itself when one is connected,
/// and after a restart: not for someone who left. Someone else then takes the
/// task over, with the old run still in its history.
#[tokio::test]
async fn a_waiting_run_does_not_resume_and_someone_else_can_take_the_task_over() {
    let w = world(false).await;
    let (ada, ben) = (w.hire("Ada").await, w.hire("Ben").await);
    let task = w.task_of(ada).await;
    w.core.start_task_work(task).await.unwrap();
    w.idle().await;
    assert_eq!(w.task(task).await.status, TaskStatus::Waiting);
    w.retire(ada).await;

    let mock = connect(&w.core).await;
    let attempts = w.core.resume_waiting().await.unwrap();
    assert_eq!(attempts.len(), 1);
    assert!(!attempts[0].started);
    assert!(
        attempts[0]
            .error
            .as_deref()
            .unwrap()
            .contains("Ada is retired")
    );
    assert_eq!(w.task(task).await.status, TaskStatus::Waiting);
    assert!(mock.requests().is_empty(), "no model was asked");

    // The same after the app closed in the middle of the work.
    let mut run = w.core.engine.store().list_for_task(task).await.unwrap()[0].clone();
    run.status = AgentStatus::Working;
    w.core.engine.store().save(&mut run).await.unwrap();
    let report = w.core.recover_interrupted_work().await.unwrap();
    assert_eq!(report.interrupted.len(), 1);
    assert!(!report.interrupted[0].resumed);
    assert!(
        report.interrupted[0]
            .not_resumed_reason
            .as_deref()
            .unwrap()
            .contains("Ada is retired")
    );
    assert!(mock.requests().is_empty());

    mock.push(MockStep::Text("Done.".into()));
    w.core.assign_and_start(task, ben).await.unwrap();
    w.idle().await;
    let view = w.core.task_view(task).await.unwrap();
    assert_eq!(view.last_error, None);
    assert_eq!(view.detail.task.status, TaskStatus::Completed);
    assert_eq!(view.left_assignee, None);
    let runs: Vec<_> = view
        .runs
        .iter()
        .map(|r| (r.employee_id, r.status))
        .collect();
    assert_eq!(
        runs,
        [(ada, AgentStatus::Failed), (ben, AgentStatus::Completed)]
    );
}

/// The run of an employee who is still here is never closed for another.
#[tokio::test]
async fn only_the_run_of_someone_who_left_makes_way() {
    let w = world(false).await;
    let (ada, ben) = (w.hire("Ada").await, w.hire("Ben").await);
    let task = w.task_of(ada).await;
    w.core.start_task_work(task).await.unwrap();
    w.idle().await;
    w.core.assign_and_start(task, ben).await.unwrap();
    w.idle().await;
    let runs = w.core.engine.store().list_for_task(task).await.unwrap();
    assert_eq!(runs.len(), 1);
    assert!(!runs[0].status.is_terminal());
}

#[tokio::test]
async fn an_automation_does_not_start_it_either() {
    let w = world(true).await;
    let ada = w.hire("Ada").await;
    let task = w.task_of(ada).await;
    w.suspend(ada).await;
    let before = w.task(task).await;
    let handle = w.core.start_automation().await.unwrap();
    let mut spec = WorkflowSpec::new(
        "Start it",
        Trigger::Manual,
        vec![Step::action(
            "start",
            "task.start",
            json!({"task_id": task}),
        )],
    );
    spec.company = Some(w.company);
    let wf = w.core.automation.create(spec).await.unwrap();
    let id = w
        .core
        .automation_run_now(&w.owner, wf.id)
        .await
        .unwrap()
        .run
        .unwrap()
        .id;
    let deadline = tokio::time::Instant::now() + WAIT;
    let run = loop {
        let run = w.core.automation_run(id).await.unwrap().run;
        if run.status == RunStatus::Failed {
            break run;
        }
        assert!(tokio::time::Instant::now() < deadline, "{:?}", run.status);
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    let error = run.error.unwrap();
    assert!(error.contains("Ada is suspended"), "{error}");
    assert_eq!(w.task(task).await, before);
    assert!(w.mock.requests().is_empty());
    handle.shutdown().await.unwrap();
}
