//! What stops the owner, raised by the real backend: every refusal carries a
//! stable code and exactly the facts its translated text names, and when the
//! owner has done what it says, the work goes on or the next thing is named.
//! Refusals of overlapping work and of results are in `overlap.rs` and
//! `outcomes.rs`.

use aai_app::AppCore;
use aai_app::simple_start::{SimpleStartRequest, StartAi};
use aai_budget::{Limit, Period, Scope};
use aai_core::id::{CompanyId, EmployeeId, TaskId};
use aai_core::{CoreError, Refusal, RefusalCode};
use aai_gateway::*;
use aai_org::{
    CompanyPatch, CompanyPolicy, NewCompany, NewDepartment, NewEmployee, PauseScope, RoleKind,
};
use aai_tasks::{NewTask, TaskStatus, Transition};
use async_trait::async_trait;
use serde_json::json;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

const WAIT: Duration = Duration::from_secs(20);

/// Answers after `delay`, so that somebody is still working.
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
    owner: aai_security::Actor,
    _dir: tempfile::TempDir,
}

async fn owner_of(core: &AppCore) -> aai_security::Actor {
    let authority = core.security.take_session_authority().unwrap();
    authority.bootstrap_owner("Owner", None).await.unwrap();
    authority.start_unlocked_session().await.unwrap().0.actor()
}

/// Connects an AI, as the owner does in "Connect an AI".
async fn connect(core: &AppCore, delay: Duration) -> MockProvider {
    connect_as(core, ProviderKind::Mock, delay).await
}

async fn connect_as(core: &AppCore, provider: ProviderKind, delay: Duration) -> MockProvider {
    let mock = MockProvider::new(&["m"]);
    let account = NewAccount {
        provider,
        display_name: "Main".into(),
        base_url: None,
        api_key: None,
        account_group: None,
        priority: Some(1),
        monthly_limit_usd: None,
    };
    let id = core.gateway.add_account(account).await.unwrap().id;
    let inner = mock.clone();
    core.gateway
        .install_provider(id, Arc::new(Slow { inner, delay }));
    core.gateway.discover_models(id).await.unwrap();
    mock
}

async fn world(delay: Duration) -> World {
    let mut w = world_without_ai().await;
    w.mock = connect(&w.core, delay).await;
    w
}

async fn world_without_ai() -> World {
    let dir = tempfile::tempdir().unwrap();
    let core = AppCore::open_in_memory_at(dir.path()).await.unwrap();
    let company = core.org.create_company(NewCompany::named("Studio")).await;
    let owner = owner_of(&core).await;
    World {
        core,
        mock: MockProvider::new(&["m"]),
        company: company.unwrap().id,
        owner,
        _dir: dir,
    }
}

/// The refusal in `result`, checked against the list the desktop app's texts
/// are written for: the same code, and every fact its text names.
fn refused<T: std::fmt::Debug>(
    result: Result<T, impl Into<CoreError>>,
    code: RefusalCode,
) -> Refusal {
    let error: CoreError = result.expect_err("refused").into();
    let refusal = error
        .refusal()
        .unwrap_or_else(|| panic!("a plain error: {error}"));
    checked(refusal.clone(), code)
}

fn checked(refusal: Refusal, code: RefusalCode) -> Refusal {
    let list = include_str!("../../../apps/desktop/src/lib/refusal-codes.json");
    let needs: BTreeMap<String, Vec<String>> = serde_json::from_str(list).unwrap();
    assert_eq!(refusal.code, code, "{refusal}");
    for fact in &needs[code.as_str()] {
        assert!(refusal.facts.contains_key(fact.as_str()), "{refusal:?}");
    }
    for id in refusal.about.values() {
        assert_eq!(id.len(), 36, "only ids: {refusal:?}");
    }
    refusal
}

impl World {
    async fn employee(&self, name: &str) -> EmployeeId {
        let mut e = NewEmployee::new(self.company, name, "Developer", RoleKind::Specialist);
        e.profile.tool_permissions = vec!["fs.read".into(), "fs.write".into()];
        self.core.org.hire_employee(e).await.unwrap().id
    }

    async fn new_task(&self, title: &str, edit: impl FnOnce(&mut NewTask)) -> TaskId {
        let mut new = NewTask::new(self.company, title);
        new.status = Some(TaskStatus::Ready);
        edit(&mut new);
        self.core.owner_tasks().create_task(new).await.unwrap().id
    }

    async fn task(&self, title: &str, who: EmployeeId) -> TaskId {
        let id = self.new_task(title, |_| {}).await;
        self.core.owner_tasks().assign(id, who).await.unwrap();
        id
    }

    async fn to(&self, id: TaskId, status: TaskStatus) -> Result<(), CoreError> {
        let tasks = self.core.owner_tasks();
        tasks.transition(id, Transition::to(status)).await?;
        Ok(())
    }

    async fn policy(&self, edit: impl FnOnce(&mut CompanyPolicy)) {
        let company = self.core.org.get_company(self.company).await.unwrap();
        let mut policy = company.policy;
        edit(&mut policy);
        let patch = CompanyPatch {
            policy: Some(policy),
            ..Default::default()
        };
        let org = &self.core.org;
        org.update_company(self.company, patch).await.unwrap();
    }

    /// What the task page says still holds `id`.
    async fn hold(&self, id: TaskId) -> Option<Refusal> {
        self.core.task_hold(&self.owner, id).await.unwrap()
    }

    async fn held_for(&self, id: TaskId, code: RefusalCode) -> Refusal {
        let hold = self.hold(id).await.expect("something holds it");
        checked(hold, code)
    }

    async fn finishes(&self, id: TaskId) {
        assert!(self.core.wait_for_idle(WAIT).await, "work did not settle");
        let task = self.core.tasks.get_task(id).await.unwrap();
        assert_eq!(task.status, TaskStatus::Completed);
    }
}

#[tokio::test]
async fn a_task_says_what_it_needs_before_it_can_start() {
    let w = world(Duration::ZERO).await;
    let ada = w.employee("Ada").await;
    let nobody = w.new_task("Write the notes", |_| {}).await;
    let r = refused(
        w.core.start_task_work(nobody).await,
        RefusalCode::TaskUnassigned,
    );
    assert_eq!(r.facts["task"], "Write the notes");
    assert_eq!(r.about["task"], nobody.to_string());

    let first = w.task("Collect the facts", ada).await;
    let second = w
        .new_task("Write the report", |t| t.dependencies = vec![first])
        .await;
    let tasks = w.core.owner_tasks();
    tasks.assign(second, ada).await.unwrap();
    let r = refused(
        w.core.assign_and_start(second, ada).await,
        RefusalCode::TaskWaits,
    );
    assert_eq!(r.facts["count"], 1);
    w.held_for(second, RefusalCode::TaskWaits).await;

    // The link is removed: nothing holds it, and it works.
    tasks.remove_dependency(second, first).await.unwrap();
    assert_eq!(w.hold(second).await, None);
    w.mock.push(MockStep::Text("Written.".into()));
    w.core.assign_and_start(second, ada).await.unwrap();
    w.finishes(second).await;
    refused(
        w.core.start_task_work(second).await,
        RefusalCode::TaskClosed,
    );
}

#[tokio::test]
async fn a_task_cannot_be_called_done_while_something_is_missing() {
    let w = world(Duration::ZERO).await;
    let ada = w.employee("Ada").await;
    let proof = w
        .new_task("Publish the page", |t| {
            t.spec.acceptance_criteria = vec!["The page opens".into()];
        })
        .await;
    let whole = w.new_task("Write the book", |_| {}).await;
    w.new_task("Write a chapter", |t| t.parent = Some(whole))
        .await;
    for id in [proof, whole] {
        w.core.owner_tasks().assign(id, ada).await.unwrap();
        w.to(id, TaskStatus::InProgress).await.unwrap();
    }
    let r = refused(
        w.to(proof, TaskStatus::Completed).await,
        RefusalCode::TaskUnproven,
    );
    assert_eq!(r.facts["count"], 1);
    let r = refused(
        w.to(whole, TaskStatus::Completed).await,
        RefusalCode::SubtasksOpen,
    );
    assert_eq!(r.about["task"], whole.to_string());
}

#[tokio::test]
async fn stops_and_pauses_are_named_one_after_the_other_until_nothing_is_left() {
    let w = world(Duration::ZERO).await;
    let ada = w.employee("Ada").await;
    let department = NewDepartment {
        company_id: w.company,
        parent_id: None,
        name: "Writing".into(),
        description: String::new(),
    };
    let org = &w.core.org;
    let department = org.create_department(department).await.unwrap().id;
    org.move_department(ada, Some(department)).await.unwrap();
    for (scope, code) in [
        (PauseScope::Employee(ada), RefusalCode::EmployeePaused),
        (
            PauseScope::Department(department),
            RefusalCode::DepartmentPaused,
        ),
        (PauseScope::Company(w.company), RefusalCode::CompanyPaused),
    ] {
        let task = w.task("Write the notes", ada).await;
        w.core.pause_work(scope, "lunch", &w.owner).await.unwrap();
        w.held_for(task, code).await;
        refused(w.core.start_task_work(task).await, code);
        // Resume, and the held work goes on by itself.
        w.mock.push(MockStep::Text("Noted.".into()));
        w.core.resume_work(scope, "", &w.owner).await.unwrap();
        w.finishes(task).await;
    }
    let task = w.task("Write more", ada).await;
    let company = w.company;
    w.core.company_work_stop(&w.owner, company).await.unwrap();
    w.core.set_emergency_stop(true).await.unwrap();

    // Three things hold it now. Each is named in turn as the owner goes along.
    w.held_for(task, RefusalCode::EmergencyStop).await;
    refused(
        w.core.start_task_work(task).await,
        RefusalCode::EmergencyStop,
    );
    w.core.set_emergency_stop(false).await.unwrap();
    let r = w.held_for(task, RefusalCode::CompanyStopped).await;
    assert_eq!(r.facts["company"], "Studio");
    refused(
        w.core.start_task_work(task).await,
        RefusalCode::CompanyStopped,
    );
}

#[tokio::test]
async fn full_hands_are_named_with_the_limit_that_can_be_raised() {
    let w = world(Duration::from_millis(1500)).await;
    let (ada, bob) = (w.employee("Ada").await, w.employee("Bob").await);
    let one = w.task("Paint the wall", ada).await;
    let two = w.task("Paint the door", ada).await;
    let three = w.task("Count the brushes", bob).await;
    w.policy(|p| p.max_concurrent_working = 1).await;
    w.mock
        .push(MockStep::Text("Painted.".into()))
        .push(MockStep::Text("Counted.".into()));
    w.core.start_task_work(one).await.unwrap();

    let r = refused(w.core.start_task_work(two).await, RefusalCode::EmployeeBusy);
    assert_eq!(r.facts["task"], "Paint the wall");
    assert_eq!(r.about["task"], one.to_string());
    w.held_for(two, RefusalCode::EmployeeBusy).await;

    let r = refused(
        w.core.start_task_work(three).await,
        RefusalCode::CompanyFull,
    );
    assert_eq!(r.facts["limit"], 1);
    // The limit is raised in the company's settings: it starts at once.
    w.policy(|p| p.max_concurrent_working = 2).await;
    assert_eq!(w.hold(three).await, None);
    w.core.start_task_work(three).await.unwrap();
    w.finishes(three).await;
}

#[tokio::test]
async fn a_full_review_queue_and_a_full_company_name_their_limits() {
    let w = world(Duration::ZERO).await;
    let ada = w.employee("Ada").await;
    let handed_in = w.task("Handed in", ada).await;
    w.to(handed_in, TaskStatus::InProgress).await.unwrap();
    w.to(handed_in, TaskStatus::Reviewing).await.unwrap();
    w.policy(|p| {
        p.review_backlog_limit = Some(1);
        p.max_employees = 1;
    })
    .await;
    let next = w.task("New work", ada).await;
    let r = w.held_for(next, RefusalCode::ReviewQueueFull).await;
    assert_eq!(
        (&r.facts["waiting"], &r.facts["limit"]),
        (&json!(1), &json!(1))
    );
    refused(
        w.core.start_task_work(next).await,
        RefusalCode::ReviewQueueFull,
    );

    let bob = || NewEmployee::new(w.company, "Bob", "Writer", RoleKind::Specialist);
    refused(
        w.core.org.hire_employee(bob()).await,
        RefusalCode::HeadcountLimit,
    );
    w.policy(|p| p.max_employees = 2).await;
    w.core.org.hire_employee(bob()).await.unwrap();
}

#[tokio::test]
async fn what_an_attempt_stopped_on_is_told_until_it_is_put_right() {
    // A held action waits for the owner's decision.
    let w = world(Duration::ZERO).await;
    let ada = w.employee("Ada").await;
    let task = w.task("Clear the desk", ada).await;
    let delete = ContentPart::ToolCall {
        id: "c1".into(),
        name: "fs_delete".into(),
        arguments: json!({ "path": "old.txt" }),
    };
    w.mock.push(MockStep::Respond(ChatResponse {
        model: "m".into(),
        message: Message {
            role: Role::Assistant,
            content: vec![delete],
        },
        stop_reason: StopReason::ToolUse,
        usage: Usage::default(),
    }));
    w.core.start_task_work(task).await.unwrap();
    assert!(w.core.wait_for_idle(WAIT).await);
    let r = w.held_for(task, RefusalCode::ApprovalWaits).await;
    assert_eq!(r.facts["employee"], "Ada");

    // The AI service did not accept the key.
    let w = world(Duration::ZERO).await;
    let ada = w.employee("Ada").await;
    let task = w.task("Write the notes", ada).await;
    let bad = ProviderError::Auth("bad key".into());
    w.mock.push(MockStep::Fail(bad));
    w.core.start_task_work(task).await.unwrap();
    assert!(w.core.wait_for_idle(WAIT).await);
    w.held_for(task, RefusalCode::AiKeyRefused).await;
    // Another AI is connected: that no longer holds the work.
    connect(&w.core, Duration::ZERO).await;
    assert_eq!(w.hold(task).await, None);

    // Practice mode still answers, but it does not stand in for a real AI.
    let w = world(Duration::ZERO).await;
    let real = connect_as(&w.core, ProviderKind::Ollama, Duration::ZERO).await;
    let ada = w.employee("Ada").await;
    let task = w.task("Write the notes", ada).await;
    real.push(MockStep::Fail(ProviderError::Auth("bad key".into())));
    w.core.start_task_work(task).await.unwrap();
    assert!(w.core.wait_for_idle(WAIT).await);
    w.held_for(task, RefusalCode::AiKeyRefused).await;
    connect_as(&w.core, ProviderKind::Ollama, Duration::ZERO).await;
    assert_eq!(w.hold(task).await, None);
}

#[tokio::test]
async fn a_used_up_spending_limit_holds_until_it_is_raised() {
    let w = world(Duration::ZERO).await;
    let ada = w.employee("Ada").await;
    let first = w.task("One", ada).await;
    let call = ContentPart::ToolCall {
        id: "c0".into(),
        name: "record_progress".into(),
        arguments: json!({}),
    };
    w.mock
        .push(MockStep::Respond(ChatResponse {
            model: "m".into(),
            message: Message {
                role: Role::Assistant,
                content: vec![call],
            },
            stop_reason: StopReason::ToolUse,
            usage: Usage {
                input_tokens: Some(1),
                output_tokens: Some(1),
                ..Default::default()
            },
        }))
        .push(MockStep::Text("Done.".into()));
    w.core.start_task_work(first).await.unwrap();
    assert!(w.core.wait_for_idle(WAIT).await);
    let cap = |tokens| {
        w.core.budget.set_cap(
            Scope::company(w.company),
            Period::Monthly,
            Limit::Tokens { tokens },
            &w.owner,
        )
    };
    cap(1_000_000).await.unwrap();
    let used = w.core.budget.status(w.company, None).await.unwrap()[0].used();
    cap(used as u64).await.unwrap();
    let next = w.task("Two", ada).await;
    w.held_for(next, RefusalCode::SpendingLimit).await;
    cap(1_000_000).await.unwrap();
    assert_eq!(w.hold(next).await, None);
}

#[tokio::test]
async fn an_employee_who_left_can_only_be_read() {
    let w = world(Duration::ZERO).await;
    let ada = w.employee("Ada").await;
    w.core.org.retire_employee(ada).await.unwrap();
    let r = refused(
        w.core.team_chat_post(&w.owner, ada, "Hello").await,
        RefusalCode::EmployeeLeft,
    );
    assert_eq!(r.facts["employee"], "Ada");
}

/// A fresh profile, only with what the desktop app's screens call.
#[tokio::test]
async fn a_new_owner_is_led_to_a_boss_and_then_to_an_ai() {
    let dir = tempfile::tempdir().unwrap();
    let core = AppCore::open_in_memory_at(dir.path()).await.unwrap();
    let owner = owner_of(&core).await;
    let start = SimpleStartRequest {
        company_id: None,
        company_name: "Moja firma".into(),
        employee_name: "Ola".into(),
        employee_title: "Asystentka".into(),
        goal: "Odpisywanie na maile".into(),
        ai: StartAi::Later,
    };
    let company = core
        .simple_start_begin(&owner, &start)
        .await
        .unwrap()
        .company_id;
    let plan = || core.plan_start(&owner, company, "A page for the shop");
    let r = refused(plan().await, RefusalCode::NoBoss);
    assert_eq!(r.about["company"], company.to_string());

    let boss = NewEmployee::new(company, "Cora", "Boss", RoleKind::Ceo);
    core.org.hire_employee(boss).await.unwrap();
    refused(plan().await, RefusalCode::NoAi);
    assert!(
        core.planning_sessions(company).await.unwrap().is_empty(),
        "a refusal leaves no failed plan behind"
    );

    // Connected: the boss is asked. Nothing says it is not connected any more.
    let mock = connect(&core, Duration::ZERO).await;
    let session = plan().await.unwrap();
    assert_eq!(session.objective, "A page for the shop");
    assert!(!mock.requests().is_empty());
}

/// Work that waited for an AI goes on when one is connected. What finds the
/// employee or the company busy then is tried again soon, not forgotten.
#[tokio::test]
async fn waiting_work_that_finds_everyone_busy_is_tried_again() {
    for company_full in [false, true] {
        let w = world_without_ai().await;
        let ada = w.employee("Ada").await;
        let other = match company_full {
            true => w.employee("Bob").await,
            false => ada,
        };
        let tasks = [w.task("One", ada).await, w.task("Two", other).await];
        for task in tasks {
            w.core.start_task_work(task).await.unwrap();
            assert!(w.core.wait_for_idle(WAIT).await);
        }
        if company_full {
            w.policy(|p| p.max_concurrent_working = 1).await;
        }

        connect(&w.core, Duration::from_secs(3)).await;
        let first = w.core.resume_waiting_if_resources_changed().await.unwrap();
        assert_eq!(first.len(), 2);
        assert_eq!(first.iter().filter(|a| a.started).count(), 1, "{first:?}");
        let held = first.iter().find(|a| !a.started).unwrap().task_id.unwrap();
        let code = match company_full {
            true => RefusalCode::CompanyFull,
            false => RefusalCode::EmployeeBusy,
        };
        refused(w.core.start_task_work(held).await, code);

        // Nothing changed about the AI, and it is still asked for again.
        let again = w.core.resume_waiting_if_resources_changed().await.unwrap();
        assert_eq!(again.len(), 1, "{again:?}");
        assert_eq!(again[0].task_id, Some(held));
        assert!(!again[0].started);

        assert!(w.core.wait_for_idle(WAIT).await);
        let last = w.core.resume_waiting_if_resources_changed().await.unwrap();
        assert!(last.len() == 1 && last[0].started, "{last:?}");
        for task in tasks {
            w.finishes(task).await;
        }
    }
}
