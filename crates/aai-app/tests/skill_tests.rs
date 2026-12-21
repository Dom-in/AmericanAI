//! Trying a saved skill test through the application: it is an ordinary task
//! for an employee who really gets the skill, started by a person, stopped by
//! the emergency stop, and judged by a person.

use aai_app::AppCore;
use aai_app::extensions::skill_tests::SKILL_TEST_KIND;
use aai_app::extensions::skills::AssignScope;
use aai_core::CoreError;
use aai_core::id::{CompanyId, EmployeeId};
use aai_gateway::*;
use aai_org::{NewCompany, NewEmployee, RoleKind};
use aai_security::{Actor, CompanyScope, NewCredential, NewUser, Role, Secret, SessionAuthority};
use aai_skills::{BUILTIN_PACKAGE_ID as PKG, SkillTestInput, TestVerdict};
use aai_tasks::{TaskFilter, TaskStatus};
use std::sync::Arc;
use std::time::Duration;

const SKILL: &str = "release-notes";
const PASSWORD: &str = "a-long-Passw0rd";
const WAIT: Duration = Duration::from_secs(20);

struct World {
    core: AppCore,
    company: CompanyId,
    ada: EmployeeId,
    owner: Actor,
    authority: SessionAuthority,
    mock: MockProvider,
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
    let boot = authority
        .bootstrap_owner("Owner", Some(NewCredential::password(PASSWORD)))
        .await
        .unwrap();
    let owner = authority
        .login(boot.owner.id, &Secret::new(PASSWORD.to_string()))
        .await
        .unwrap()
        .0
        .actor();
    World {
        core,
        company,
        ada,
        owner,
        authority,
        mock,
        _dir: dir,
    }
}

impl World {
    async fn give_skill(&self) {
        let grant = format!("skill.{PKG}/{SKILL}");
        for who in [None, Some(self.ada)] {
            self.core
                .extension_grant_set(&self.owner, self.company, who, &grant, true)
                .await
                .unwrap();
        }
        self.core
            .skill_assign(&self.owner, PKG, SKILL, AssignScope::Global, true)
            .await
            .unwrap();
    }

    async fn save(&self) -> String {
        let input = SkillTestInput {
            name: "Two fixes".into(),
            input: "Write release notes for two fixes.".into(),
            expects: vec!["fixed".into(), "upgrade".into()],
        };
        self.core
            .skill_test_save(&self.owner, PKG, SKILL, None, input)
            .await
            .unwrap()
            .id
    }

    async fn task_count(&self) -> usize {
        self.core
            .tasks
            .list_tasks(&TaskFilter::default())
            .await
            .unwrap()
            .len()
    }
}

#[tokio::test]
async fn a_try_is_a_normal_task_whose_answer_is_checked() {
    let w = world().await;
    let test = w.save().await;
    assert!(
        w.core
            .skill_testers(&w.owner, PKG, SKILL)
            .await
            .unwrap()
            .is_empty()
    );
    w.give_skill().await;
    let testers = w.core.skill_testers(&w.owner, PKG, SKILL).await.unwrap();
    assert_eq!(testers.len(), 1);
    assert_eq!(testers[0].employee_id, w.ada);

    w.mock
        .push(MockStep::Text("Fixed: two crashes. Nothing else.".into()));
    let started = w
        .core
        .skill_test_start(&w.owner, &test, w.ada)
        .await
        .unwrap();
    assert_eq!(started.not_started, None);
    assert!(w.core.wait_for_idle(WAIT).await, "work did not settle");

    let task = w.core.tasks.get_task(started.task_id).await.unwrap();
    assert_eq!(task.spec.kind.as_deref(), Some(SKILL_TEST_KIND));
    assert_eq!(task.assignee, Some(w.ada));
    let views = w.core.skill_tests(&w.owner, PKG, SKILL).await.unwrap();
    let run = &views[0].runs[0];
    assert_eq!(run.run.version, aai_skills::BUILTIN_VERSION);
    assert_eq!(run.task_status, Some(TaskStatus::Completed));
    assert_eq!(
        run.answer.as_deref(),
        Some("Fixed: two crashes. Nothing else.")
    );
    let found: Vec<bool> = run.checks.iter().map(|c| c.found).collect();
    assert_eq!(found, [true, false]);

    let judged = w
        .core
        .skill_test_judge(&w.owner, &run.run.id, Some(TestVerdict::Good))
        .await
        .unwrap();
    assert_eq!(judged.run.verdict, Some(TestVerdict::Good));

    // Deleting the test leaves the work that was done.
    w.core.skill_test_delete(&w.owner, &test).await.unwrap();
    assert!(
        w.core
            .skill_tests(&w.owner, PKG, SKILL)
            .await
            .unwrap()
            .is_empty()
    );
    assert_eq!(w.task_count().await, 1);
}

#[tokio::test]
async fn nothing_is_created_when_a_try_is_refused() {
    let w = world().await;
    let test = w.save().await;

    // The employee does not have the skill.
    let refused = w.core.skill_test_start(&w.owner, &test, w.ada).await;
    assert!(
        matches!(refused, Err(CoreError::Conflict(_))),
        "{refused:?}"
    );
    w.give_skill().await;

    // Only a person starts, changes or removes one.
    for actor in [Actor::System, Actor::Employee(w.ada)] {
        assert!(matches!(
            w.core.skill_test_start(&actor, &test, w.ada).await,
            Err(CoreError::PermissionDenied(_))
        ));
        assert!(matches!(
            w.core.skill_test_delete(&actor, &test).await,
            Err(CoreError::PermissionDenied(_))
        ));
    }

    // The emergency stop.
    w.core.set_emergency_stop(true).await.unwrap();
    assert!(matches!(
        w.core.skill_test_start(&w.owner, &test, w.ada).await,
        Err(e) if e.is_refused_for(aai_core::RefusalCode::EmergencyStop)
    ));
    assert_eq!(w.task_count().await, 0);
    assert!(
        w.core.skill_tests(&w.owner, PKG, SKILL).await.unwrap()[0]
            .runs
            .is_empty()
    );
}

#[tokio::test]
async fn a_test_is_changed_only_under_its_own_skill() {
    let w = world().await;
    let test = w.save().await;
    let input = SkillTestInput {
        name: "Changed".into(),
        input: "Other request.".into(),
        expects: vec![],
    };
    let other = w
        .core
        .skill_test_save(&w.owner, PKG, "meeting-actions", Some(&test), input.clone())
        .await;
    assert!(matches!(other, Err(CoreError::Invalid(_))), "{other:?}");
    let saved = w
        .core
        .skill_test_save(&w.owner, PKG, SKILL, Some(&test), input)
        .await
        .unwrap();
    assert_eq!((saved.id, saved.name), (test, "Changed".to_string()));
}

#[tokio::test]
async fn people_see_tries_only_of_companies_in_their_scope() {
    let w = world().await;
    let test = w.save().await;
    w.give_skill().await;
    w.mock.push(MockStep::Text("Fixed: one crash.".into()));
    let started = w
        .core
        .skill_test_start(&w.owner, &test, w.ada)
        .await
        .unwrap();
    assert!(w.core.wait_for_idle(WAIT).await, "work did not settle");
    let other = w
        .core
        .org
        .create_company(NewCompany::named("Other"))
        .await
        .unwrap()
        .id;

    for (name, company, sees) in [("Vera", w.company, 1), ("Otto", other, 0)] {
        let user = w
            .core
            .security
            .create_user(
                &w.owner,
                NewUser {
                    display_name: name.into(),
                    role: Role::Viewer,
                    scope: CompanyScope::only([company]),
                    credential: NewCredential::password(PASSWORD),
                },
            )
            .await
            .unwrap();
        let person = w
            .authority
            .login(user.id, &Secret::new(PASSWORD.to_string()))
            .await
            .unwrap()
            .0
            .actor();
        let tests = w.core.skill_tests(&person, PKG, SKILL).await.unwrap();
        assert_eq!(tests[0].runs.len(), sees, "{name}");
        let testers = w.core.skill_testers(&person, PKG, SKILL).await.unwrap();
        assert_eq!(testers.len(), sees, "{name}");

        // A viewer changes nothing, whichever company it is.
        assert!(matches!(
            w.core.skill_test_start(&person, &test, w.ada).await,
            Err(CoreError::PermissionDenied(_))
        ));
        assert!(matches!(
            w.core
                .skill_test_judge(&person, &started.run.id, Some(TestVerdict::Bad))
                .await,
            Err(CoreError::PermissionDenied(_))
        ));
    }
    let runs = w.core.skill_tests(&w.owner, PKG, SKILL).await.unwrap();
    assert_eq!(runs[0].runs[0].run.verdict, None);
}
