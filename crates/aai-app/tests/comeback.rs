//! Hire, retire and bring back, the way the desktop app does it: nothing the
//! employee had before may act again until the owner says so.

use aai_app::AppCore;
use aai_app::automations::plain::{PhraseReading, ScheduledTaskDraft};
use aai_core::id::{CompanyId, EmployeeId};
use aai_core::{CoreError, RiskLevel};
use aai_gateway::*;
use aai_org::{
    Comeback, EmploymentStatus, NewCompany, NewEmployee, PauseScope, RoleKind, WakeRules,
};
use aai_security::grants::{ActionKind, ArgScope, CallScope};
use aai_security::{
    Actor, AuditOutcome, AuditQuery, CompanyScope, NewCredential, NewUser, Role, Secret,
    SessionAuthority,
};
use aai_tasks::{NewTask, TaskStatus};
use serde_json::json;
use std::sync::Arc;
use std::time::Duration;

struct World {
    core: AppCore,
    mock: MockProvider,
    authority: SessionAuthority,
    owner: Actor,
    company: CompanyId,
    ada: EmployeeId,
    _dir: tempfile::TempDir,
}

/// A company with Ada, who may read files, wakes on a timer, has a task, an
/// automation and an "always allow", and then retires.
async fn world() -> World {
    let dir = tempfile::tempdir().unwrap();
    let core = AppCore::open_in_memory_at(dir.path()).await.unwrap();
    let mock = MockProvider::new(&["m"]);
    let authority = core.security.take_session_authority().unwrap();
    // With a password, so that a second person can sign in as well.
    let password = "Owner-long-Passw0rd";
    let boot = authority
        .bootstrap_owner("Owner", Some(NewCredential::password(password)))
        .await
        .unwrap();
    let owner = authority
        .login(boot.owner.id, &Secret::new(password.to_string()))
        .await
        .unwrap()
        .0
        .actor();
    let account = core
        .admin_add_account(
            &owner,
            NewAccount {
                provider: ProviderKind::Mock,
                display_name: "Main".into(),
                base_url: None,
                api_key: None,
                account_group: None,
                priority: Some(1),
                monthly_limit_usd: None,
            },
        )
        .await
        .unwrap();
    core.gateway
        .install_provider(account.id, Arc::new(mock.clone()));
    core.gateway.discover_models(account.id).await.unwrap();
    let company = core
        .admin_create_company(&owner, NewCompany::named("Studio"))
        .await
        .unwrap()
        .id;
    let mut new = NewEmployee::new(company, "Ada", "Developer", RoleKind::Specialist);
    new.profile.tool_permissions = vec!["fs.read".into()];
    let ada = core.admin_hire_employee(&owner, new).await.unwrap().id;
    let timer = WakeRules {
        timer_enabled: true,
        cooldown_seconds: 0,
        ..WakeRules::default()
    };
    core.org.set_wake_rules(ada, timer, &owner).await.unwrap();
    let PhraseReading::Understood(p) =
        core.schedule_phrase_read("every weekday at 9:00 write the news")
    else {
        panic!("the sentence was not understood")
    };
    let draft = ScheduledTaskDraft {
        company_id: company,
        employee_id: Some(ada),
        task: p.task,
        spec: p.spec,
        timezone: "Europe/Warsaw".into(),
        check: None,
        model: None,
    };
    core.automation_create_scheduled_task(&owner, &draft, true)
        .await
        .unwrap();
    let call = CallScope {
        company,
        employee: ada,
        tool: "shell.run".into(),
        action: ActionKind::Execute,
        risk: RiskLevel::Medium,
        arguments: json!({ "command": "cargo test" }),
        working_folder: "C:/work".into(),
        summary: "Run the tests".into(),
    };
    core.grants
        .create_standing(&owner, &call, ArgScope::Exact, None, "fine")
        .await
        .unwrap();
    World {
        core,
        mock,
        authority,
        owner,
        company,
        ada,
        _dir: dir,
    }
}

fn how(restore: bool) -> Comeback {
    Comeback {
        manager_id: None,
        department_id: None,
        restore_rights: Some(restore),
        pause_reason: "Just back".into(),
    }
}

#[tokio::test]
async fn nothing_from_before_acts_until_the_owner_resumes_them() {
    let w = world().await;
    let mut new = NewTask::new(w.company, "Write the notes");
    new.status = Some(TaskStatus::Ready);
    let task = w.core.owner_tasks().create_task(new).await.unwrap().id;
    w.core.owner_tasks().assign(task, w.ada).await.unwrap();
    w.core.admin_retire_employee(&w.owner, w.ada).await.unwrap();

    let seen = w.core.employee_comeback(&w.owner, w.ada).await.unwrap();
    assert_eq!(seen.place.tools, vec!["fs.read".to_string()]);
    assert!(seen.place.timer_on);
    assert_eq!((seen.standing_approvals, seen.open_tasks), (1, 1));
    assert_eq!(seen.automations.len(), 1);

    let back = w
        .core
        .admin_bring_back_employee(&w.owner, w.ada, how(false))
        .await
        .unwrap();
    assert_eq!(back.status, EmploymentStatus::Available);
    assert!(w.core.org.effective_tools(w.ada).await.unwrap().is_empty());
    let grants = w.core.grants.list(&w.owner, w.company, Some(w.ada), false);
    assert!(grants.await.unwrap().is_empty(), "always-allow has ended");

    // Neither the timer nor asking for the task starts anything.
    let pass = w.core.wake_pass(aai_core::now()).await.unwrap();
    assert!(pass.started.is_empty() && pass.deferred.is_empty());
    match w.core.start_task_work(task).await {
        Err(e) => {
            assert!(
                e.is_refused_for(aai_core::RefusalCode::EmployeePaused),
                "{e}"
            );
            assert!(e.reason().contains("Just back"), "{e}");
        }
        other => panic!("work started: {other:?}"),
    }
    assert!(w.mock.requests().is_empty(), "no model was asked");

    w.mock.push(MockStep::Text("Notes written.".into()));
    w.core
        .resume_work(PauseScope::Employee(w.ada), "", &w.owner)
        .await
        .unwrap();
    assert!(w.core.wait_for_idle(Duration::from_secs(20)).await);
    assert!(!w.mock.requests().is_empty(), "resumed work goes on");
}

#[tokio::test]
async fn giving_the_tools_back_is_the_owners_recorded_choice() {
    let w = world().await;
    w.core.admin_retire_employee(&w.owner, w.ada).await.unwrap();
    w.core
        .admin_bring_back_employee(&w.owner, w.ada, how(true))
        .await
        .unwrap();
    assert_eq!(
        w.core.org.effective_tools(w.ada).await.unwrap(),
        vec!["fs.read".to_string()]
    );
    let grants = w.core.grants.list(&w.owner, w.company, Some(w.ada), false);
    assert!(
        grants.await.unwrap().is_empty(),
        "always-allow ends even with the tools"
    );
    for action in [
        "employee.hire",
        "employee.grant_permissions",
        "grant.revoke",
    ] {
        assert!(
            recorded(&w, action, AuditOutcome::Allowed).await,
            "{action} is on record"
        );
    }
}

#[tokio::test]
async fn a_refused_return_changes_nothing_and_only_the_owner_may_try() {
    let w = world().await;
    w.core.admin_retire_employee(&w.owner, w.ada).await.unwrap();
    let password = "Max-long-Passw0rd";
    let user = w
        .core
        .security
        .create_user(
            &w.owner,
            NewUser {
                display_name: "Max".into(),
                role: Role::Admin,
                scope: CompanyScope::All,
                credential: NewCredential::password(password),
            },
        )
        .await
        .unwrap();
    let admin = w
        .authority
        .login(user.id, &Secret::new(password.to_string()))
        .await
        .unwrap()
        .0
        .actor();
    for actor in [&admin, &Actor::System, &Actor::Employee(w.ada)] {
        let r = w
            .core
            .admin_bring_back_employee(actor, w.ada, how(true))
            .await;
        assert!(matches!(r, Err(CoreError::PermissionDenied(_))), "{r:?}");
    }
    assert!(recorded(&w, "employee.hire", AuditOutcome::Denied).await);

    let mut nowhere = how(true);
    nowhere.manager_id = Some(EmployeeId::new());
    assert!(
        w.core
            .admin_bring_back_employee(&w.owner, w.ada, nowhere)
            .await
            .is_err()
    );
    let e = w.core.org.get_employee(w.ada).await.unwrap();
    assert_eq!(e.status, EmploymentStatus::Retired);
    let grants = w.core.grants.list(&w.owner, w.company, Some(w.ada), false);
    assert_eq!(grants.await.unwrap().len(), 1, "nothing was taken away");
}

async fn recorded(w: &World, action: &str, outcome: AuditOutcome) -> bool {
    let filter = AuditQuery {
        action: Some(action.into()),
        ..Default::default()
    };
    w.core
        .security
        .query_audit(&w.owner, &filter)
        .await
        .unwrap()
        .entries
        .iter()
        .any(|r| r.outcome == outcome)
}
