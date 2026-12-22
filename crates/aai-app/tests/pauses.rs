//! Owner pauses in the real work loop: a pause holds work at pick-up, says
//! why in Activity once, and a resume starts the held work again.

use aai_app::AppCore;
use aai_core::ApprovalPolicy;
use aai_core::EventKind;
use aai_core::id::{CompanyId, EmployeeId, TaskId};
use aai_gateway::*;
use aai_org::{NewCompany, NewEmployee, PauseScope, RoleKind};
use aai_tasks::{NewTask, TaskStatus};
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

async fn world(policy: ApprovalPolicy) -> World {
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
    let mut new = NewCompany::named("Studio");
    new.policy.approval_policy = policy;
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

    async fn status(&self, task: TaskId) -> TaskStatus {
        self.core.tasks.get_task(task).await.unwrap().status
    }

    async fn idle(&self) {
        assert!(self.core.wait_for_idle(WAIT).await, "work did not settle");
    }
}

#[tokio::test]
async fn a_paused_employee_is_not_started_and_resuming_picks_the_work_up() {
    let w = world(ApprovalPolicy::AskForHighRisk).await;
    let ada = w.employee("Ada").await;
    let task = w.task("Write the notes", ada).await;
    let mut events = w.core.bus.subscribe();
    w.core
        .pause_work(PauseScope::Employee(ada), "On holiday", &w.owner)
        .await
        .unwrap();
    let before = w.status(task).await;

    let refused = w.core.start_task_work(task).await;
    match refused {
        Err(e) if e.is_refused_for(aai_core::RefusalCode::EmployeePaused) => {
            let m = e.to_string();
            assert!(m.contains("held") && m.contains("On holiday"), "{m}")
        }
        other => panic!("a paused employee was started: {other:?}"),
    }
    assert_eq!(
        w.status(task).await,
        before,
        "a pause does not touch the task"
    );
    assert!(w.mock.requests().is_empty(), "no model was asked");
    let held = w.core.work_held(Some(w.company));
    assert_eq!(held.len(), 1);
    assert_eq!((held[0].task_id, held[0].employee_id), (task, ada));
    assert!(held[0].reason.contains("employee paused by the owner"));
    // Activity hears about it once, however often the work is asked for.
    let _ = w.core.start_task_work(task).await;
    let mut announced = 0;
    while let Ok(e) = events.try_recv() {
        if e.kind == EventKind::TaskUpdated && e.payload["change"] == "held_by_pause" {
            announced += 1;
        }
    }
    assert_eq!(announced, 1);

    w.mock.push(MockStep::Text("Done.".into()));
    let (_, restarted) = w
        .core
        .resume_work(PauseScope::Employee(ada), "", &w.owner)
        .await
        .unwrap();
    assert_eq!(restarted.len(), 1);
    assert!(restarted[0].started, "{:?}", restarted[0].error);
    w.idle().await;
    assert_eq!(w.status(task).await, TaskStatus::Completed);
    assert!(w.core.work_held(None).is_empty());
}

#[tokio::test]
async fn a_company_pause_holds_every_employee_and_only_a_person_can_pause() {
    let w = world(ApprovalPolicy::AskForHighRisk).await;
    let ada = w.employee("Ada").await;
    let task = w.task("Write the notes", ada).await;
    let not_human = w
        .core
        .pause_work(
            PauseScope::Company(w.company),
            "x",
            &aai_security::Actor::System,
        )
        .await;
    assert!(not_human.is_err(), "the system cannot pause work");
    w.core
        .pause_work(PauseScope::Company(w.company), "Quarter close", &w.owner)
        .await
        .unwrap();
    assert!(matches!(
        w.core.start_task_work(task).await,
        Err(e) if e.is_refused_for(aai_core::RefusalCode::CompanyPaused)
    ));
    assert!(w.core.work_held(None)[0].reason.contains("company paused"));
}
