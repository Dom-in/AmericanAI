//! Learning from reviews, through the application: a send-back becomes a
//! lesson, the next attempt is given it, the owner can see, delete and switch
//! off lessons, and review numbers come from recorded history only.

use aai_app::AppCore;
use aai_core::CoreError;
use aai_core::id::{CompanyId, EmployeeId, TaskId};
use aai_gateway::*;
use aai_org::{NewCompany, NewEmployee, RoleKind};
use aai_tasks::{NewTask, TaskStatus};
use aai_workforce::LESSONS_BEGIN;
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
    let (session, _) = authority.start_unlocked_session().await.unwrap();
    World {
        core,
        mock,
        company,
        owner: session.actor(),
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
        new.spec.acceptance_criteria = vec!["Has a troubleshooting section".into()];
        let t = self.core.owner_tasks().create_task(new).await.unwrap();
        self.core.owner_tasks().assign(t.id, who).await.unwrap();
        t.id
    }

    async fn idle(&self) {
        assert!(self.core.wait_for_idle(WAIT).await, "work did not settle");
    }

    fn last_system_prompt(&self) -> String {
        self.mock
            .requests()
            .last()
            .and_then(|r| r.system.clone())
            .unwrap_or_default()
    }
}

#[tokio::test]
async fn a_send_back_becomes_a_lesson_the_next_attempt_is_given() {
    let w = world().await;
    let ada = w.employee("Ada").await;
    let task = w.task("Write the guide", ada).await;

    // Nothing recorded yet: no lessons and no rate, not a zero.
    let stats = w.core.employee_review_stats(ada).await.unwrap();
    assert_eq!(stats.tasks_reviewed, 0);
    assert_eq!(stats.first_pass_rate, None);
    assert!(w.core.employee_lessons(ada).await.unwrap().is_empty());

    w.mock.push(MockStep::Text("Guide written.".into()));
    w.core.start_task_work(task).await.unwrap();
    w.idle().await;
    assert!(!w.last_system_prompt().contains(LESSONS_BEGIN));

    w.mock.push(MockStep::Text("Added troubleshooting.".into()));
    w.core
        .review_send_back(
            &w.owner,
            task,
            "Always include a troubleshooting section",
            true,
        )
        .await
        .unwrap();
    w.idle().await;

    let lessons = w.core.employee_lessons(ada).await.unwrap();
    assert_eq!(lessons.len(), 1, "{lessons:?}");
    // The restarted attempt was given the lesson in its instructions.
    let prompt = w.last_system_prompt();
    assert!(prompt.contains(LESSONS_BEGIN), "{prompt}");

    let stats = w.core.employee_review_stats(ada).await.unwrap();
    assert_eq!(stats.tasks_reviewed, 1);
    assert_eq!(stats.first_pass_accepted, 0);
    assert_eq!(stats.first_pass_rate, Some(0.0));
    assert_eq!(stats.send_backs, 1);
    assert_eq!(stats.lessons, 1);
    assert!(stats.learning_enabled);
}

#[tokio::test]
async fn the_owner_deletes_lessons_and_switches_learning_off_and_both_are_audited() {
    let w = world().await;
    let ada = w.employee("Ada").await;
    let task = w.task("Write the guide", ada).await;
    w.mock.push(MockStep::Text("Guide written.".into()));
    w.core.start_task_work(task).await.unwrap();
    w.idle().await;
    w.core
        .review_send_back(&w.owner, task, "Cite your sources", false)
        .await
        .unwrap();
    let lesson = w.core.employee_lessons(ada).await.unwrap()[0].memory.id;

    // Only a signed-in human decides.
    let system = aai_security::Actor::System;
    assert!(matches!(
        w.core.lesson_delete(&system, ada, lesson).await,
        Err(CoreError::PermissionDenied(_))
    ));
    assert_eq!(w.core.employee_lessons(ada).await.unwrap().len(), 1);

    w.core.lesson_delete(&w.owner, ada, lesson).await.unwrap();
    assert!(w.core.employee_lessons(ada).await.unwrap().is_empty());
    assert!(matches!(
        w.core.lesson_delete(&w.owner, ada, lesson).await,
        Err(CoreError::NotFound { .. })
    ));

    w.core
        .learning_set_enabled(&w.owner, ada, false)
        .await
        .unwrap();
    assert!(
        !w.core
            .employee_review_stats(ada)
            .await
            .unwrap()
            .learning_enabled
    );

    // Switched off: the next send-back teaches nothing.
    w.mock.push(MockStep::Text("Cited.".into()));
    w.core.start_task_work(task).await.unwrap();
    w.idle().await;
    w.core
        .review_send_back(&w.owner, task, "Use primary sources only", false)
        .await
        .unwrap();
    assert!(w.core.employee_lessons(ada).await.unwrap().is_empty());

    let count = |outcome: aai_security::AuditOutcome| {
        let core = w.core.clone();
        async move {
            let q = aai_security::AuditQuery {
                action: Some("employee.update".into()),
                outcome: Some(outcome),
                ..Default::default()
            };
            core.security.audit().query(&q).await.unwrap().entries.len()
        }
    };
    assert_eq!(count(aai_security::AuditOutcome::Denied).await, 1);
    assert_eq!(count(aai_security::AuditOutcome::Failed).await, 1);
    // Two deletes and the switch were allowed (the second delete then failed).
    assert_eq!(count(aai_security::AuditOutcome::Allowed).await, 3);
}
