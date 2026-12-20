//! Suggested work through the application: off by default, one model call as
//! the employee behind the budget gate, pauses and the emergency stop, and a
//! suggestion that stays a suggestion until the owner adds it.

use aai_app::AppCore;
use aai_app::assistant::AcceptChoices;
use aai_assistant::staff::SuggestionOutcome;
use aai_assistant::{ApplyResult, StaffAction, StaffFilter, StaffProposalStatus};
use aai_budget::{Limit, Period, Scope};
use aai_core::CoreError;
use aai_core::id::{CompanyId, EmployeeId, TaskId};
use aai_gateway::*;
use aai_org::{NewCompany, NewEmployee, PauseScope, RoleKind};
use aai_security::{
    Actor, AuditQuery, CompanyScope, NewCredential, NewUser, Role, Secret, SessionAuthority,
};
use aai_tasks::{NewTask, Task, TaskFilter, TaskResult, TaskStatus, Transition};
use serde_json::json;
use std::sync::Arc;

struct World {
    core: AppCore,
    mock: MockProvider,
    company: CompanyId,
    ada: EmployeeId,
    owner: Actor,
    authority: SessionAuthority,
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
    let ada = core
        .org
        .hire_employee(NewEmployee::new(
            company,
            "Ada",
            "Writer",
            RoleKind::Specialist,
        ))
        .await
        .unwrap()
        .id;
    let authority = core.security.take_session_authority().unwrap();
    // With a password: further users need the app lock.
    let secret = "Owner-long-Passw0rd";
    let boot = authority
        .bootstrap_owner("Owner", Some(NewCredential::password(secret)))
        .await
        .unwrap();
    let owner = authority
        .login(boot.owner.id, &Secret::new(secret.to_string()))
        .await
        .unwrap()
        .0
        .actor();
    World {
        core,
        mock,
        company,
        ada,
        owner,
        authority,
        _dir: dir,
    }
}

impl World {
    async fn switch_on(&self, limit: u32) {
        self.core
            .suggested_work_set(&self.owner, self.company, true, limit)
            .await
            .unwrap();
    }

    async fn finish(&self, title: &str) -> TaskId {
        let mut new = NewTask::new(self.company, title);
        new.status = Some(TaskStatus::Ready);
        new.assignee = Some(self.ada);
        let id = self.core.owner_tasks().create_task(new).await.unwrap().id;
        self.core
            .tasks
            .transition(id, Transition::to(TaskStatus::InProgress))
            .await
            .unwrap();
        let result = TaskResult {
            summary: "Done.".into(),
            ..Default::default()
        };
        self.core.tasks.complete(id, result).await.unwrap();
        id
    }

    fn will_suggest(&self, title: &str) {
        self.mock.push(MockStep::Respond(ChatResponse {
            model: "m".into(),
            message: Message {
                role: aai_gateway::Role::Assistant,
                content: vec![ContentPart::ToolCall {
                    id: "c".into(),
                    name: "suggest_task".into(),
                    arguments: json!({
                        "title": title, "description": "Into Polish.", "reason": "Most readers are Polish."
                    }),
                }],
            },
            stop_reason: StopReason::ToolUse,
            usage: Usage {
                input_tokens: Some(10),
                output_tokens: Some(5),
                ..Default::default()
            },
        }));
    }

    async fn tasks(&self) -> Vec<Task> {
        self.core
            .tasks
            .list_tasks(&TaskFilter::company(self.company))
            .await
            .unwrap()
    }

    fn calls(&self) -> usize {
        self.mock.requests().len()
    }
}

#[tokio::test]
async fn nobody_is_asked_until_the_owner_switches_it_on() {
    let w = world().await;
    w.finish("Write the post").await;
    assert!(w.core.suggested_work_pass().await.unwrap().is_empty());
    let r = w
        .core
        .suggested_work_set(&Actor::System, w.company, true, 3)
        .await;
    assert!(matches!(r, Err(CoreError::PermissionDenied(_))), "{r:?}");
    assert!(
        !w.core
            .suggested_work(&w.owner, w.company)
            .await
            .unwrap()
            .enabled
    );

    w.switch_on(3).await;
    // Finished before it was switched on: still not asked.
    assert!(w.core.suggested_work_pass().await.unwrap().is_empty());
    assert_eq!(w.calls(), 0);
    let audit = w
        .core
        .security
        .query_audit(&w.owner, &AuditQuery::default())
        .await
        .unwrap();
    assert!(
        audit
            .entries
            .iter()
            .any(|e| e.action == "company.update" && e.details["suggested_work"]["enabled"] == true),
        "{audit:?}"
    );
}

#[tokio::test]
async fn a_suggestion_waits_and_adding_it_creates_a_task_that_is_not_started() {
    let w = world().await;
    w.switch_on(3).await;
    let done = w.finish("Write the post").await;
    w.will_suggest("Translate the post");
    let asked = w.core.suggested_work_pass().await.unwrap();
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0].outcome, SuggestionOutcome::Suggested, "{asked:?}");
    assert_eq!((asked[0].task_id, w.calls()), (done, 1));
    // The same finished task is not asked about again.
    assert!(w.core.suggested_work_pass().await.unwrap().is_empty());
    assert_eq!(w.tasks().await.len(), 1, "a suggestion is not a task");

    let view = w.core.suggested_work(&w.owner, w.company).await.unwrap();
    assert_eq!((view.used_today, view.waiting.len()), (1, 1));
    assert_eq!(
        view.last_check.unwrap().employee_name.as_deref(),
        Some("Ada")
    );
    let p = &view.waiting[0];
    assert!(matches!(&p.action, StaffAction::AddTask { employee_id, .. } if *employee_id == w.ada));

    // Not a person: refused, still waiting.
    let r = w
        .core
        .assistant_accept_staff_proposal(&Actor::System, p.id, AcceptChoices::default())
        .await;
    assert!(matches!(r, Err(CoreError::PermissionDenied(_))), "{r:?}");
    let added = w
        .core
        .assistant_accept_staff_proposal(&w.owner, p.id, AcceptChoices::default())
        .await
        .unwrap();
    assert_eq!(added.apply_result, Some(ApplyResult::Applied), "{added:?}");
    let tasks = w.tasks().await;
    let new = tasks
        .iter()
        .find(|t| t.title == "Translate the post")
        .expect("the task was added");
    assert_eq!(new.status, TaskStatus::Backlog);
    assert_eq!(new.assignee, Some(w.ada));
    assert!(new.description.contains("Suggested by Ada"));
    assert!(w.core.work_running().is_empty(), "nothing was started");
    assert!(
        w.core
            .suggested_work(&w.owner, w.company)
            .await
            .unwrap()
            .waiting
            .is_empty()
    );
}

#[tokio::test]
async fn a_dismissed_suggestion_creates_nothing_and_does_not_come_back() {
    let w = world().await;
    w.switch_on(3).await;
    w.finish("Write the post").await;
    w.will_suggest("Translate the post");
    w.core.suggested_work_pass().await.unwrap();
    let id = w
        .core
        .suggested_work(&w.owner, w.company)
        .await
        .unwrap()
        .waiting[0]
        .id;
    let p = w
        .core
        .assistant
        .reject_staff_proposal(id, &w.owner, None)
        .await
        .unwrap();
    assert_eq!(p.status, StaffProposalStatus::Rejected);
    w.finish("Write the next post").await;
    w.will_suggest("translate the post");
    let asked = w.core.suggested_work_pass().await.unwrap();
    assert_eq!(asked[0].outcome, SuggestionOutcome::Dropped, "{asked:?}");
    assert!(
        w.core
            .suggested_work(&w.owner, w.company)
            .await
            .unwrap()
            .waiting
            .is_empty()
    );
    assert_eq!(w.tasks().await.len(), 2);
}

#[tokio::test]
async fn stops_and_pauses_hold_the_question_back_without_using_it_up() {
    let w = world().await;
    w.switch_on(3).await;
    w.finish("Write the post").await;

    w.core.set_emergency_stop(true).await.unwrap();
    assert!(w.core.suggested_work_pass().await.unwrap().is_empty());
    w.core.set_emergency_stop(false).await.unwrap();

    w.core
        .pause_work(PauseScope::Employee(w.ada), "On holiday", &w.owner)
        .await
        .unwrap();
    assert!(w.core.suggested_work_pass().await.unwrap().is_empty());
    assert_eq!(w.calls(), 0);
    let view = w.core.suggested_work(&w.owner, w.company).await.unwrap();
    assert_eq!((view.used_today, view.last_check), (0, None));

    w.core
        .resume_work(PauseScope::Employee(w.ada), "", &w.owner)
        .await
        .unwrap();
    w.will_suggest("Translate the post");
    let asked = w.core.suggested_work_pass().await.unwrap();
    assert_eq!(asked[0].outcome, SuggestionOutcome::Suggested, "{asked:?}");
}

#[tokio::test]
async fn a_spending_cap_stops_the_call_and_the_owner_is_told_why() {
    let w = world().await;
    w.switch_on(3).await;
    w.core
        .budget
        .set_cap(
            Scope::employee(w.company, w.ada),
            Period::Daily,
            Limit::Tokens { tokens: 1 },
            &w.owner,
        )
        .await
        .unwrap();
    w.finish("Write the post").await;
    let asked = w.core.suggested_work_pass().await.unwrap();
    assert_eq!(asked[0].outcome, SuggestionOutcome::Blocked, "{asked:?}");
    assert!(asked[0].detail.is_some());
    assert_eq!(w.calls(), 0, "no model was called");
}

#[tokio::test]
async fn the_daily_limit_counts_calls_not_ideas() {
    let w = world().await;
    w.switch_on(1).await;
    w.finish("Write the post").await;
    w.mock.push(MockStep::Text("I would translate it.".into()));
    let asked = w.core.suggested_work_pass().await.unwrap();
    // Not one of the offered answers: nothing is made of it.
    assert_eq!(asked[0].outcome, SuggestionOutcome::Dropped, "{asked:?}");
    w.finish("Write another post").await;
    assert!(w.core.suggested_work_pass().await.unwrap().is_empty());
    assert_eq!(w.calls(), 1);
}

#[tokio::test]
async fn another_companys_user_can_neither_read_nor_switch_it() {
    let w = world().await;
    w.switch_on(3).await;
    w.finish("Write the post").await;
    w.will_suggest("Translate the post");
    w.core.suggested_work_pass().await.unwrap();
    let other = w
        .core
        .org
        .create_company(NewCompany::named("Bakery"))
        .await
        .unwrap()
        .id;
    let secret = "Vic-long-Passw0rd";
    let user = w
        .core
        .security
        .create_user(
            &w.owner,
            NewUser {
                display_name: "Vic".into(),
                role: Role::Viewer,
                scope: CompanyScope::only([other]),
                credential: NewCredential::password(secret),
            },
        )
        .await
        .unwrap();
    let vic = w
        .authority
        .login(user.id, &Secret::new(secret.to_string()))
        .await
        .unwrap()
        .0
        .actor();
    assert!(w.core.suggested_work(&vic, other).await.is_ok());
    let r = w.core.suggested_work(&vic, w.company).await;
    assert!(matches!(r, Err(CoreError::PermissionDenied(_))), "{r:?}");
    // The assistant's inbox is no way around it.
    let every = |company| StaffFilter {
        company,
        ..Default::default()
    };
    let inbox = w
        .core
        .assistant_staff_proposals(&w.owner, every(None))
        .await
        .unwrap();
    assert_eq!(inbox.len(), 1, "the owner sees the suggestion");
    let seen = w
        .core
        .assistant_staff_proposals(&vic, every(None))
        .await
        .unwrap();
    assert!(seen.is_empty(), "{seen:?}");
    let r = w
        .core
        .assistant_staff_proposals(&vic, every(Some(w.company)))
        .await;
    assert!(matches!(r, Err(CoreError::PermissionDenied(_))), "{r:?}");
    // Nor may a viewer switch it on in the company they do see.
    let r = w.core.suggested_work_set(&vic, other, true, 3).await;
    assert!(matches!(r, Err(CoreError::PermissionDenied(_))), "{r:?}");
}
