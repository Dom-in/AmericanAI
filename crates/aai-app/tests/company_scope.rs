//! Reading one company's content needs that company in the user's scope;
//! lists across companies leave the others out, counts included.

use aai_app::search::GlobalSearchQuery;
use aai_app::{ActivityQuery, AppCore, Change, Readable};
use aai_core::id::{CompanyId, EmployeeId, ProjectId, TaskId};
use aai_core::{CoreError, Event, EventKind};
use aai_org::{NewCompany, NewEmployee, RoleKind};
use aai_security::{
    Actor, AuditOutcome, AuditQuery, CompanyScope, NewCredential, NewUser, Role, Secret,
    SessionAuthority,
};
use aai_tasks::{ColumnKey, NewProject, NewTask, TaskFilter, TaskStatus, Transition};
use serde_json::json;

/// A company with one employee, task and project, all named after it.
struct Firm {
    id: CompanyId,
    employee: EmployeeId,
    task: TaskId,
    project: ProjectId,
}

struct World {
    core: AppCore,
    authority: SessionAuthority,
    owner: Actor,
    bank: Firm,
    farm: Firm,
    _dir: tempfile::TempDir,
}

fn password(name: &str) -> String {
    format!("{name}-long-Passw0rd")
}

async fn firm(core: &AppCore, name: &str) -> Firm {
    let id = core
        .org
        .create_company(NewCompany::named(name))
        .await
        .unwrap()
        .id;
    let person = format!("{name} Person Orbit");
    let employee = core
        .org
        .hire_employee(NewEmployee::new(
            id,
            &person,
            "Developer",
            RoleKind::Specialist,
        ))
        .await
        .unwrap()
        .id;
    let tasks = core.owner_tasks();
    let mut new = NewTask::new(id, format!("{name} orbit task"));
    new.status = Some(TaskStatus::Ready);
    let task = tasks.create_task(new).await.unwrap().id;
    let project = tasks
        .create_project(NewProject::new(id, format!("{name} orbit project")))
        .await
        .unwrap()
        .id;
    Firm {
        id,
        employee,
        task,
        project,
    }
}

async fn world() -> World {
    let dir = tempfile::tempdir().unwrap();
    let core = AppCore::open_in_memory_at(dir.path()).await.unwrap();
    let authority = core.security.take_session_authority().unwrap();
    let boot = authority
        .bootstrap_owner("Owner", Some(NewCredential::password(password("Owner"))))
        .await
        .unwrap();
    let owner = authority
        .login(boot.owner.id, &Secret::new(password("Owner")))
        .await
        .unwrap()
        .0
        .actor();
    let (bank, farm) = (firm(&core, "Bank").await, firm(&core, "Farm").await);
    World {
        core,
        authority,
        owner,
        bank,
        farm,
        _dir: dir,
    }
}

impl World {
    /// A signed-in viewer who may see `company` only.
    async fn viewer(&self, name: &str, company: CompanyId) -> Actor {
        self.person(name, Role::Viewer, company).await
    }

    async fn person(&self, name: &str, role: Role, company: CompanyId) -> Actor {
        let new = NewUser {
            display_name: name.into(),
            role,
            scope: CompanyScope::only([company]),
            credential: NewCredential::password(password(name)),
        };
        let user = self
            .core
            .security
            .create_user(&self.owner, new)
            .await
            .unwrap();
        self.authority
            .login(user.id, &Secret::new(password(name)))
            .await
            .unwrap()
            .0
            .actor()
    }
}

fn parts(f: &Firm) -> [Readable; 5] {
    [
        Readable::Company(f.id),
        Readable::CompanyWork(f.id),
        Readable::Employee(f.employee),
        Readable::Task(f.task),
        Readable::Project(f.project),
    ]
}

#[tokio::test]
async fn one_companys_content_is_read_only_inside_its_scope() {
    let w = world().await;
    let vera = w.viewer("Vera", w.bank.id).await;

    for what in parts(&w.bank) {
        w.core.reading(&vera, what).await.unwrap();
    }
    let everything = parts(&w.bank).into_iter().chain(parts(&w.farm));
    for what in everything.chain([Readable::EveryCompany]) {
        w.core.reading(&w.owner, what).await.unwrap();
    }

    for what in parts(&w.farm).into_iter().chain([Readable::EveryCompany]) {
        let refused = w.core.reading(&vera, what).await.map(drop).unwrap_err();
        assert!(
            matches!(refused, CoreError::PermissionDenied(_)),
            "{what:?}: {refused}"
        );
        // The refusal names neither the thing nor its company.
        let text = refused.to_string();
        assert!(!text.contains("Farm"), "{text}");
        assert!(!text.contains(&w.farm.id.to_string()), "{text}");
    }
    // Every refusal is on the audit trail, with the company where there is one.
    let q = AuditQuery {
        outcome: Some(AuditOutcome::Denied),
        ..Default::default()
    };
    let denied = w.core.security.audit().query(&q).await.unwrap().entries;
    assert_eq!(denied.len(), 6);
    let farm = denied
        .iter()
        .filter(|e| e.company_id.as_deref() == Some(w.farm.id.to_string().as_str()))
        .count();
    assert_eq!(farm, 5);

    // AI employees and the system read nothing this way.
    for actor in [Actor::Employee(w.bank.employee), Actor::System] {
        for what in parts(&w.bank) {
            assert!(w.core.reading(&actor, what).await.is_err());
        }
    }
}

#[tokio::test]
async fn lists_across_companies_leave_the_others_out() {
    let w = world().await;
    let vera = w.viewer("Vera", w.bank.id).await;
    for f in [&w.bank, &w.farm] {
        for id in [w.bank.task, w.farm.task] {
            // One event per company about its own task, and one that also
            // names the other company's task.
            let event = Event::new(
                EventKind::TaskUpdated,
                format!("{} saw {id}", f.id),
                json!({ "company_id": f.id, "task_id": id }),
            );
            w.core.db.events().append(&event).await.unwrap();
        }
    }
    let nowhere = Event::new(EventKind::TaskUpdated, "no company", json!({}));
    w.core.db.events().append(&nowhere).await.unwrap();

    // Companies and Home.
    assert_eq!(w.core.companies_for(&w.owner).await.unwrap().len(), 2);
    let mine = w.core.companies_for(&vera).await.unwrap();
    assert_eq!(mine.len(), 1);
    assert_eq!(mine[0].id, w.bank.id);
    let home = w.core.briefing_for(&vera).await.unwrap();
    assert_eq!(home.companies.len(), 1);
    assert_eq!(home.companies[0].id, w.bank.id);
    assert!(home.recovery.is_none());
    let home = w.core.briefing_for(&w.owner).await.unwrap();
    assert_eq!(home.companies.len(), 2);

    // Search: the same word is in both companies' records.
    let find = |company: Option<CompanyId>| GlobalSearchQuery {
        text: "orbit".into(),
        company,
        limit_per_kind: None,
    };
    let all = w.core.global_search_for(&w.owner, find(None)).await;
    assert_eq!(all.unwrap().hits.len(), 6);
    let some = w.core.global_search_for(&vera, find(None)).await.unwrap();
    assert_eq!(some.hits.len(), 3);
    assert!(some.hits.iter().all(|h| h.company_id == Some(w.bank.id)));
    // Naming a hidden company reads like naming one that does not exist.
    let hidden = w.core.global_search_for(&vera, find(Some(w.farm.id))).await;
    assert!(
        matches!(hidden, Err(CoreError::NotFound { .. })),
        "{hidden:?}"
    );

    // Activity: only events wholly inside the scope, also when paging.
    let updates = || ActivityQuery {
        kinds: vec![EventKind::TaskUpdated],
        ..Default::default()
    };
    let all = w.core.activity_for(&w.owner, updates()).await.unwrap();
    assert!(all.events.len() >= 5, "{}", all.events.len());
    let page = w.core.activity_for(&vera, updates()).await.unwrap();
    assert!(!page.events.is_empty());
    for e in &page.events {
        let text = format!("{} {}", e.summary, e.payload);
        assert!(!text.contains(&w.farm.id.to_string()), "{text}");
        assert!(!text.contains(&w.farm.task.to_string()), "{text}");
        assert_ne!(e.summary, "no company");
    }
    assert!(!page.names.companies.contains_key(&w.farm.id.to_string()));
    let theirs = ActivityQuery {
        company: Some(w.farm.id),
        ..Default::default()
    };
    let none = w.core.activity_for(&vera, theirs).await.unwrap();
    assert!(none.events.is_empty() && none.next.is_none());
}

#[tokio::test]
async fn counts_do_not_give_away_other_companies_work() {
    let w = world().await;
    let vera = w.viewer("Vera", w.bank.id).await;
    // One blocked task in the other company, none in Vera's.
    let block = Transition::to(TaskStatus::Blocked).with_reason("waiting for rain");
    w.core
        .owner_tasks()
        .transition(w.farm.task, block)
        .await
        .unwrap();

    assert_eq!(
        w.core.work_counts_for(&w.owner).await.unwrap(),
        w.core.work_counts().await.unwrap()
    );
    assert_eq!(
        w.core
            .work_counts_for(&w.owner)
            .await
            .unwrap()
            .blocked_tasks,
        1
    );
    let fred = w.viewer("Fred", w.farm.id).await;
    assert_eq!(
        w.core.work_counts_for(&fred).await.unwrap().blocked_tasks,
        1
    );
    assert_eq!(
        w.core.work_counts_for(&vera).await.unwrap().blocked_tasks,
        0
    );
    let home = w.core.briefing_for(&vera).await.unwrap();
    assert!(home.blocked_tasks.is_empty());
    assert!(w.core.work_running_for(&vera).await.unwrap().is_empty());
    assert!(w.core.work_held_for(&vera, None).await.unwrap().is_empty());

    // The task list of a named company, as the desktop reads it.
    let filter = TaskFilter::company(w.farm.id);
    let what = Readable::work_of(filter.company);
    assert!(w.core.reading(&vera, what).await.is_err());
    assert_eq!(
        w.core
            .reading(&fred, what)
            .await
            .unwrap()
            .tasks
            .list_tasks(&filter)
            .await
            .unwrap()
            .len(),
        1
    );
}

fn changes(f: &Firm) -> [Change; 5] {
    [
        Change::NewTask(f.id),
        Change::Task(f.task),
        Change::CancelTask(f.task),
        Change::NewProject(f.id),
        Change::Project(f.project),
    ]
}

#[tokio::test]
async fn tasks_projects_and_work_are_changed_only_inside_the_scope() {
    let w = world().await;
    let before = w.core.tasks.get_task(w.farm.task).await.unwrap();

    // Whatever the role, another company's work is out of reach.
    for (name, role) in [("Max", Role::Manager), ("Mia", Role::Member)] {
        let person = w.person(name, role, w.bank.id).await;
        for change in changes(&w.bank) {
            w.core.changing(&person, change).await.unwrap();
        }
        let theirs = changes(&w.farm).into_iter().chain([Change::EveryCompany]);
        for change in theirs {
            let refused = w.core.changing(&person, change).await.map(drop);
            let err = refused.unwrap_err();
            assert!(
                matches!(err, CoreError::PermissionDenied(_)),
                "{change:?}: {err}"
            );
            assert!(!err.to_string().contains(&w.farm.id.to_string()), "{err}");
        }
    }
    let q = AuditQuery {
        outcome: Some(AuditOutcome::Denied),
        ..Default::default()
    };
    let denied = w.core.security.audit().query(&q).await.unwrap().entries;
    assert_eq!(denied.len(), 12, "each refusal is on the audit trail");
    for action in ["task.create", "task.update", "task.cancel"] {
        assert!(denied.iter().any(|e| e.action == action), "{action}");
    }

    // A viewer changes nothing, not even in their own company; nor do AI
    // employees and the system through this door.
    let vera = w.viewer("Vera", w.bank.id).await;
    for actor in [vera, Actor::Employee(w.bank.employee), Actor::System] {
        for change in changes(&w.bank) {
            assert!(w.core.changing(&actor, change).await.is_err());
        }
    }
    let everything = changes(&w.bank).into_iter().chain(changes(&w.farm));
    for change in everything.chain([Change::EveryCompany]) {
        w.core.changing(&w.owner, change).await.unwrap();
    }
    // Asking changed nothing.
    let after = w.core.tasks.get_task(w.farm.task).await.unwrap();
    assert_eq!(after, before);
}

#[test]
fn cancelling_is_asked_for_as_cancelling() {
    let t = TaskId::new();
    let cancel = ColumnKey::Core(TaskStatus::Cancelled);
    assert_eq!(Change::column(t, &cancel), Change::CancelTask(t));
    let ready = ColumnKey::Core(TaskStatus::Ready);
    assert_eq!(Change::column(t, &ready), Change::Task(t));
    let phase = ColumnKey::Phase("design".into());
    assert_eq!(Change::column(t, &phase), Change::Task(t));
}
