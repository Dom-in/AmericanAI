//! The router's per-employee fallback in employee runs (aai-app
//! `run_hooks::FallbackModels`), against mock providers and an in-memory
//! database.

use aai_app::AppCore;
use aai_app::run_hooks::RUN_CONTEXT_KEY;
use aai_core::id::{CompanyId, EmployeeId, TaskId};
use aai_gateway::*;
use aai_org::{NewCompany, NewEmployee, RoleKind};
use aai_router::fallback::{ChainEntry, ChainTarget, FallbackChain, StepRules};
use aai_tasks::{NewTask, TaskStatus};
use serde_json::json;
use std::sync::Arc;
use std::time::Duration;

const WAIT: Duration = Duration::from_secs(20);

struct World {
    core: AppCore,
    company: CompanyId,
    _owner: aai_security::Actor,
    _dir: tempfile::TempDir,
}

async fn owner_session(core: &AppCore) -> aai_security::Actor {
    let authority = core.security.take_session_authority().unwrap();
    authority.bootstrap_owner("Owner", None).await.unwrap();
    let (session, _token) = authority.start_unlocked_session().await.unwrap();
    session.actor()
}

async fn add_mock(core: &AppCore, name: &str, priority: i64) -> (ProviderAccount, MockProvider) {
    let mock = MockProvider::new(&["m"]);
    let acc = core
        .gateway
        .add_account(NewAccount {
            provider: ProviderKind::Mock,
            display_name: name.into(),
            base_url: None,
            api_key: None,
            account_group: None,
            priority: Some(priority),
            monthly_limit_usd: None,
        })
        .await
        .unwrap();
    core.gateway
        .install_provider(acc.id, Arc::new(mock.clone()));
    core.gateway.discover_models(acc.id).await.unwrap();
    (acc, mock)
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
    let owner = owner_session(&core).await;
    World {
        core,
        company,
        _owner: owner,
        _dir: dir,
    }
}

impl World {
    async fn employee(&self, tools: &[&str]) -> EmployeeId {
        let mut e = NewEmployee::new(self.company, "Ada", "Developer", RoleKind::Specialist);
        e.profile.tool_permissions = tools.iter().map(|t| t.to_string()).collect();
        self.core.org.hire_employee(e).await.unwrap().id
    }

    async fn run_task(&self, title: &str, who: EmployeeId) -> TaskId {
        let mut new = NewTask::new(self.company, title);
        new.status = Some(TaskStatus::Ready);
        let t = self.core.owner_tasks().create_task(new).await.unwrap();
        self.core.owner_tasks().assign(t.id, who).await.unwrap();
        self.core.start_task_work(t.id).await.unwrap();
        assert!(self.core.wait_for_idle(WAIT).await, "work did not settle");
        t.id
    }
}

#[tokio::test]
async fn an_exhausted_account_hands_the_same_conversation_to_the_next_option() {
    let w = world().await;
    let (a, first) = add_mock(&w.core, "First", 1).await;
    let (b, second) = add_mock(&w.core, "Second", 2).await;
    let step = |account| ChainEntry {
        target: ChainTarget {
            model_id: Some("m".into()),
            provider: None,
            account_id: Some(account),
        },
        rules: StepRules::default(),
    };
    w.core
        .router
        .set_default_fallback_chain(&FallbackChain::new(vec![step(a.id), step(b.id)]))
        .await
        .unwrap();
    first.push(MockStep::Fail(ProviderError::QuotaExhausted(
        "no credit".into(),
    )));
    second.push(MockStep::Text("Finished on the backup.".into()));
    let ada = w.employee(&[]).await;

    let task = w.run_task("Summarise the plan", ada).await;

    let view = w.core.task_view(task).await.unwrap();
    assert_eq!(view.detail.task.status, TaskStatus::Completed);
    // The run was stamped with its employee, so the router chose for Ada.
    let run = w.core.engine.store().get(view.runs[0].id).await.unwrap();
    assert_eq!(
        run.state.needs.policy[RUN_CONTEXT_KEY]["employee_id"],
        json!(ada.to_string())
    );
    let (to_first, to_second) = (first.requests(), second.requests());
    assert_eq!((to_first.len(), to_second.len()), (1, 1));
    // Nothing of the conversation was lost on the way.
    for m in &to_first[0].messages {
        assert!(to_second[0].messages.contains(m), "lost {m:?}");
    }
    // The backup is told what happened: the handover is added to the prompt.
    let (sys_a, sys_b) = (
        to_first[0].system.clone().unwrap(),
        to_second[0].system.clone().unwrap(),
    );
    assert!(
        sys_b.starts_with(&sys_a) && sys_b.contains("Handover report"),
        "{sys_b}"
    );
    // The router counted the failure against the exhausted account only.
    // (Both accounts are the same provider and model, so the router treats
    // the second as the preferred step on another account, not a fallback.)
    let breakers = w.core.router.breakers().await.unwrap();
    assert!(
        breakers.iter().any(|x| x.account_id == Some(a.id)),
        "{breakers:?}"
    );
    assert!(breakers.iter().all(|x| x.account_id != Some(b.id)));
}

/// Look for held work as the 30-second tick does, until nothing starts.
async fn ticks(w: &World) {
    for _ in 0..8 {
        w.core.resume_waiting_if_resources_changed().await.unwrap();
        assert!(w.core.wait_for_idle(WAIT).await, "work did not settle");
    }
}

/// Three tasks of one employee, all waiting because the key was rejected.
async fn rejected(w: &World, mock: &MockProvider) -> Vec<TaskId> {
    let ada = w.employee(&[]).await;
    mock.push(MockStep::Fail(ProviderError::Auth("bad key".into())));
    let mut tasks = Vec::new();
    for title in ["One", "Two", "Three"] {
        tasks.push(w.run_task(title, ada).await);
    }
    ticks(w).await;
    assert_eq!(
        mock.requests().len(),
        1,
        "a rejected key is asked only once"
    );
    for t in &tasks {
        let task = w.core.tasks.get_task(*t).await.unwrap();
        assert_eq!(task.status, TaskStatus::Waiting);
        let why = task.status_reason.unwrap().message;
        assert!(why.contains("rejected credentials"), "{why}");
    }
    tasks
}

async fn all_done(w: &World, tasks: &[TaskId]) {
    for t in tasks {
        let task = w.core.tasks.get_task(*t).await.unwrap();
        assert_eq!(task.status, TaskStatus::Completed, "{}", task.title);
    }
}

#[tokio::test]
async fn a_successful_test_lets_every_held_task_continue() {
    let w = world().await;
    let (acc, mock) = add_mock(&w.core, "Work", 1).await;
    let tasks = rejected(&w, &mock).await;

    w.core
        .gateway
        .test_connection(acc.id, ConnectionTestOptions::default())
        .await
        .unwrap();
    assert!(w.core.router.breakers().await.unwrap().is_empty());
    ticks(&w).await;
    all_done(&w, &tasks).await;
}

#[tokio::test]
async fn a_replaced_key_is_tried_by_one_request_and_not_trusted() {
    let w = world().await;
    let (acc, mock) = add_mock(&w.core, "Work", 1).await;
    let tasks = rejected(&w, &mock).await;
    let replace = async |key: &str| {
        let patch = AccountPatch {
            api_key: Some(key.into()),
            ..Default::default()
        };
        w.core
            .admin_update_account(&w._owner, acc.id, patch)
            .await
            .unwrap();
        w.core
            .gateway
            .install_provider(acc.id, Arc::new(mock.clone()));
    };

    // Wrong again: one request, and the work waits as before.
    mock.push(MockStep::Fail(ProviderError::Auth("bad key".into())));
    replace("still-wrong").await;
    ticks(&w).await;
    assert_eq!(mock.requests().len(), 2, "one request decides");
    for t in &tasks {
        assert_eq!(
            w.core.tasks.get_task(*t).await.unwrap().status,
            TaskStatus::Waiting
        );
    }

    replace("right").await;
    ticks(&w).await;
    all_done(&w, &tasks).await;
}
