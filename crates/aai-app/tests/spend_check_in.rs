//! Spend check-ins end to end: a real task run stops before the model call,
//! the owner's answer is audited, and "keep going" starts the task again.

use aai_app::AppCore;
use aai_budget::{CheckInAnswer, Money};
use aai_core::CoreError;
use aai_core::id::{AccountId, CompanyId, TaskId};
use aai_gateway::*;
use aai_org::{NewCompany, NewEmployee, RoleKind};
use aai_security::{
    Actor, AuditQuery, CompanyScope, NewCredential, NewUser, Role as UserRole, Secret,
};
use aai_storage::sqlx;
use aai_tasks::{NewTask, TaskStatus};
use std::sync::Arc;
use std::time::Duration;

struct World {
    core: AppCore,
    owner: Actor,
    mock: MockProvider,
    account: AccountId,
    company: CompanyId,
    _dir: tempfile::TempDir,
}

async fn world() -> World {
    let dir = tempfile::tempdir().unwrap();
    let core = AppCore::open_in_memory_at(dir.path()).await.unwrap();
    let authority = core.security.take_session_authority().unwrap();
    if authority.needs_bootstrap().await.unwrap() {
        authority.bootstrap_owner("Owner", None).await.unwrap();
    }
    let owner = authority.start_unlocked_session().await.unwrap().0.actor();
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
        .unwrap()
        .id;
    core.gateway
        .install_provider(account, Arc::new(mock.clone()));
    core.gateway.discover_models(account).await.unwrap();
    let company = core
        .org
        .create_company(NewCompany::named("Studio"))
        .await
        .unwrap()
        .id;
    let audit = core
        .budget
        .set_check_in_amount(company, Some(Money::usd_cents(100).unwrap()), &owner)
        .await
        .unwrap();
    core.record_budget_change(&owner, &audit).await;
    World {
        core,
        owner,
        mock,
        account,
        company,
        _dir: dir,
    }
}

impl World {
    /// An assigned task that has already cost 1.50 USD, worked on until it stops.
    async fn held_task(&self) -> TaskId {
        let ada = self
            .core
            .org
            .hire_employee(NewEmployee::new(
                self.company,
                "Ada",
                "Developer",
                RoleKind::Specialist,
            ))
            .await
            .unwrap()
            .id;
        let mut new = NewTask::new(self.company, "Write the report");
        new.status = Some(TaskStatus::Ready);
        let task = self.core.owner_tasks().create_task(new).await.unwrap().id;
        self.core.owner_tasks().assign(task, ada).await.unwrap();
        sqlx::query(
            "INSERT INTO model_usage (id, at, account_id, model_id, task_id, purpose,
                input_tokens, output_tokens, cost_usd, latency_ms, success)
             VALUES ('earlier', ?, ?, 'm', ?, 'test', 10, 10, 1.5, 1, 1)",
        )
        .bind(aai_storage::ts(aai_core::now()))
        .bind(self.account.to_string())
        .bind(task.to_string())
        .execute(self.core.db.pool())
        .await
        .unwrap();
        self.core.start_task_work(task).await.unwrap();
        assert!(self.core.wait_for_idle(Duration::from_secs(20)).await);
        task
    }

    async fn status(&self, task: TaskId) -> TaskStatus {
        self.core.tasks.get_task(task).await.unwrap().status
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn keep_going_is_audited_and_starts_the_task_again() {
    let w = world().await;
    let task = w.held_task().await;
    assert!(w.mock.requests().is_empty(), "held before the model call");
    assert_eq!(w.status(task).await, TaskStatus::Waiting);
    let waiting = w.core.budget.check_ins(w.company).await.unwrap();
    assert_eq!(waiting.len(), 1);
    assert_eq!(waiting[0].task_title, "Write the report");

    let paused = w
        .core
        .answer_spend_check_in(&w.owner, task, CheckInAnswer::KeepPaused)
        .await
        .unwrap();
    assert!(!paused.resumed && paused.not_resumed.is_none());
    assert!(w.mock.requests().is_empty());

    w.mock.push(MockStep::Text("Finished.".into()));
    let reply = w
        .core
        .answer_spend_check_in(&w.owner, task, CheckInAnswer::KeepGoing)
        .await
        .unwrap();
    assert!(reply.resumed, "{:?}", reply.not_resumed);
    assert!(w.core.wait_for_idle(Duration::from_secs(20)).await);
    assert!(!w.mock.requests().is_empty(), "the model is called now");

    let rows = w
        .core
        .security
        .audit()
        .query(&AuditQuery::default())
        .await
        .unwrap();
    let count = |action: &str| rows.entries.iter().filter(|r| r.action == action).count();
    assert_eq!(count("budget.check_in.set"), 1);
    assert_eq!(count("budget.check_in.answer"), 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_emergency_stop_wins_over_keep_going() {
    let w = world().await;
    let task = w.held_task().await;
    w.core.set_emergency_stop(true).await.unwrap();
    let reply = w
        .core
        .answer_spend_check_in(&w.owner, task, CheckInAnswer::KeepGoing)
        .await
        .unwrap();
    assert!(!reply.resumed);
    assert!(reply.not_resumed.is_some(), "the owner is told why");
    assert!(w.mock.requests().is_empty());
}

#[tokio::test]
async fn only_people_who_may_view_the_company_read_its_check_ins() {
    const PASSWORD: &str = "a-long-Passw0rd";
    let core = AppCore::open_in_memory().await.unwrap();
    let mut companies = Vec::new();
    for name in ["Studio", "Elsewhere"] {
        let c = core.org.create_company(NewCompany::named(name)).await;
        companies.push(c.unwrap().id);
    }
    let (mine, other) = (companies[0], companies[1]);
    let authority = core.security.take_session_authority().unwrap();
    let boot = authority
        .bootstrap_owner("Olga", Some(NewCredential::password(PASSWORD)))
        .await
        .unwrap();
    let login = authority
        .login(boot.owner.id, &Secret::new(PASSWORD.to_string()))
        .await;
    let owner = login.unwrap().0.actor();
    let user = core
        .security
        .create_user(
            &owner,
            NewUser {
                display_name: "Max".into(),
                role: UserRole::Member,
                scope: CompanyScope::only([mine]),
                credential: NewCredential::password(PASSWORD),
            },
        )
        .await
        .unwrap();
    let login = authority
        .login(user.id, &Secret::new(PASSWORD.to_string()))
        .await;
    let member = login.unwrap().0.actor();

    assert_eq!(
        core.spend_check_in_amount(&member, mine).await.unwrap(),
        None
    );
    assert!(
        core.spend_check_ins(&member, mine)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(matches!(
        core.spend_check_in_amount(&member, other).await,
        Err(CoreError::PermissionDenied(_))
    ));
    assert!(matches!(
        core.spend_check_ins(&member, other).await,
        Err(CoreError::PermissionDenied(_))
    ));
}
