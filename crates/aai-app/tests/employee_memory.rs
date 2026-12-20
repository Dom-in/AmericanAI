//! The owner's memory editor: what an employee keeps is listed, can be
//! corrected and deleted one by one or all at once, deletes really remove
//! the stored rows (versions, vectors, keyword index, lesson provenance),
//! other employees' memories cannot be reached, and every change is a
//! human decision on the audit trail.

use aai_app::AppCore;
use aai_app::employee_memory::MemoryEdit;
use aai_core::CoreError;
use aai_core::id::{CompanyId, EmployeeId, TaskId};
use aai_gateway::*;
use aai_memory::{Kind, MemoryId, MemoryService, NewMemory, Scope, Source};
use aai_org::{NewCompany, NewEmployee, RoleKind};
use aai_security::{
    AuditOutcome, AuditQuery, CompanyScope, NewCredential, NewUser, Role as UserRole, Secret,
    SessionAuthority,
};
use aai_storage::sqlx;
use aai_tasks::{NewTask, TaskStatus};
use std::sync::Arc;
use std::time::Duration;

const WAIT: Duration = Duration::from_secs(20);

struct World {
    core: AppCore,
    memory: MemoryService,
    mock: MockProvider,
    company: CompanyId,
    owner: aai_security::Actor,
    authority: SessionAuthority,
    _dir: tempfile::TempDir,
}

fn password(name: &str) -> String {
    format!("{name}-long-Passw0rd")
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
    // The app lock is on, so other people can sign in with their own role.
    let boot = authority
        .bootstrap_owner("Owner", Some(NewCredential::password(password("Owner"))))
        .await
        .unwrap();
    let (session, _) = authority
        .login(boot.owner.id, &Secret::new(password("Owner")))
        .await
        .unwrap();
    // The same database the app's memory service uses, standing in for the
    // employee's memory tool.
    let memory = MemoryService::new(&core.db);
    World {
        core,
        memory,
        mock,
        company,
        owner: session.actor(),
        authority,
        _dir: dir,
    }
}

impl World {
    async fn person(&self, name: &str, role: UserRole, scope: CompanyScope) -> aai_security::Actor {
        let user = self
            .core
            .security
            .create_user(
                &self.owner,
                NewUser {
                    display_name: name.into(),
                    role,
                    scope,
                    credential: NewCredential::password(password(name)),
                },
            )
            .await
            .unwrap();
        let (session, _) = self
            .authority
            .login(user.id, &Secret::new(password(name)))
            .await
            .unwrap();
        session.actor()
    }

    async fn employee(&self, name: &str) -> EmployeeId {
        let e = NewEmployee::new(self.company, name, "Developer", RoleKind::Specialist);
        self.core.org.hire_employee(e).await.unwrap().id
    }

    async fn note(&self, who: EmployeeId, text: &str) -> MemoryId {
        let new = NewMemory::new(
            Scope::Employee(who),
            Kind::Convention,
            text,
            Source::run(aai_core::id::RunId::new()),
        )
        .created_by(who);
        self.memory.remember(new).await.unwrap().memory().id
    }

    async fn lesson(&self, who: EmployeeId) -> MemoryId {
        let mut new = NewTask::new(self.company, "Write the guide");
        new.status = Some(TaskStatus::Ready);
        // Without acceptance criteria finished work completes at once and
        // there is no review to send back.
        new.spec.acceptance_criteria = vec!["Names its sources".into()];
        let task: TaskId = self.core.owner_tasks().create_task(new).await.unwrap().id;
        self.core.owner_tasks().assign(task, who).await.unwrap();
        self.mock.push(MockStep::Text("Guide written.".into()));
        self.core.start_task_work(task).await.unwrap();
        assert!(self.core.wait_for_idle(WAIT).await);
        self.core
            .review_send_back(&self.owner, task, "Always cite the primary source", false)
            .await
            .unwrap();
        self.core.employee_lessons(who).await.unwrap()[0].memory.id
    }

    async fn rows(&self, table: &str, column: &str, id: MemoryId) -> i64 {
        sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
            "SELECT COUNT(*) FROM {table} WHERE {column} = ?"
        )))
        .bind(id.to_string())
        .fetch_one(self.core.db.pool())
        .await
        .unwrap()
    }

    async fn stored_anywhere(&self, id: MemoryId) -> i64 {
        self.rows("memories", "id", id).await
            + self.rows("memory_versions", "memory_id", id).await
            + self.rows("memory_vectors", "memory_id", id).await
            + self
                .rows("memory_lesson_occurrences", "memory_id", id)
                .await
    }

    async fn audited(&self, outcome: AuditOutcome) -> usize {
        let q = AuditQuery {
            action: Some("employee.update".into()),
            outcome: Some(outcome),
            ..Default::default()
        };
        self.core
            .security
            .audit()
            .query(&q)
            .await
            .unwrap()
            .entries
            .len()
    }
}

#[tokio::test]
async fn the_owner_lists_corrects_and_deletes_memories_for_real() {
    let w = world().await;
    let ada = w.employee("Ada").await;
    let lesson = w.lesson(ada).await;
    let note = w
        .note(
            ada,
            "The staging database is reset every Monday at 06:00 UTC.",
        )
        .await;

    let listed = w.core.employee_memory(&w.owner, ada).await.unwrap();
    assert_eq!(listed.total, 2);
    let kinds: Vec<Kind> = listed.items.iter().map(|m| m.kind).collect();
    assert!(kinds.contains(&Kind::Lesson) && kinds.contains(&Kind::Convention));

    // Correct the note: a new version, and the new wording is what is stored.
    let edited = w
        .core
        .employee_memory_update(
            &w.owner,
            ada,
            note,
            MemoryEdit {
                title: None,
                content: Some("The staging database is reset every Sunday at 06:00 UTC.".into()),
            },
        )
        .await
        .unwrap();
    assert_eq!(edited.version, 2);
    assert!(edited.content.contains("Sunday"));
    // An empty memory is refused (delete it instead).
    assert!(matches!(
        w.core
            .employee_memory_update(
                &w.owner,
                ada,
                note,
                MemoryEdit {
                    title: None,
                    content: Some("  ".into())
                }
            )
            .await,
        Err(CoreError::Invalid(_))
    ));
    // Lessons can be corrected too.
    w.core
        .employee_memory_update(
            &w.owner,
            ada,
            lesson,
            MemoryEdit {
                title: None,
                content: Some("Cite the primary source for every figure.".into()),
            },
        )
        .await
        .unwrap();
    let lessons = w.core.employee_lessons(ada).await.unwrap();
    assert_eq!(
        lessons[0].memory.content,
        "Cite the primary source for every figure."
    );

    // Deleting removes the memory, its history, vectors and provenance.
    assert!(
        w.stored_anywhere(note).await > 1,
        "versions and a vector exist"
    );
    w.core
        .employee_memory_delete(&w.owner, ada, note)
        .await
        .unwrap();
    assert_eq!(w.stored_anywhere(note).await, 0);
    let fts: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM memories_fts WHERE memories_fts MATCH 'staging'")
            .fetch_one(w.core.db.pool())
            .await
            .unwrap();
    assert_eq!(fts, 0, "the keyword index forgot it too");
    assert!(matches!(
        w.core.employee_memory_delete(&w.owner, ada, note).await,
        Err(CoreError::NotFound { .. })
    ));

    // Forget all: lessons included, nothing left.
    assert!(w.stored_anywhere(lesson).await > 0);
    let removed = w
        .core
        .employee_memory_forget_all(&w.owner, ada)
        .await
        .unwrap();
    assert_eq!(removed, 1);
    assert_eq!(w.stored_anywhere(lesson).await, 0);
    assert_eq!(
        w.core.employee_memory(&w.owner, ada).await.unwrap().total,
        0
    );
    assert!(w.core.employee_lessons(ada).await.unwrap().is_empty());
}

#[tokio::test]
async fn other_employees_memories_are_out_of_reach_and_refusals_are_audited() {
    let w = world().await;
    let ada = w.employee("Ada").await;
    let bob = w.employee("Bob").await;
    let bobs = w
        .note(
            bob,
            "Bob's build cache lives in the D drive scratch folder.",
        )
        .await;
    let adas = w
        .note(ada, "Ada prefers small pull requests with one change each.")
        .await;

    // Through Ada, Bob's memory is not found, and stays.
    assert!(matches!(
        w.core.employee_memory_delete(&w.owner, ada, bobs).await,
        Err(CoreError::NotFound { .. })
    ));
    assert!(matches!(
        w.core
            .employee_memory_update(
                &w.owner,
                ada,
                bobs,
                MemoryEdit {
                    title: Some("x".into()),
                    content: None
                }
            )
            .await,
        Err(CoreError::NotFound { .. })
    ));
    assert_eq!(w.rows("memories", "id", bobs).await, 1);

    // Only a signed-in person decides; employees and the system are refused.
    for actor in [
        aai_security::Actor::System,
        aai_security::Actor::Employee(ada),
    ] {
        assert!(matches!(
            w.core.employee_memory_delete(&actor, ada, adas).await,
            Err(CoreError::PermissionDenied(_))
        ));
        assert!(matches!(
            w.core.employee_memory_forget_all(&actor, ada).await,
            Err(CoreError::PermissionDenied(_))
        ));
        assert!(matches!(
            w.core.employee_memory(&actor, ada).await,
            Err(CoreError::PermissionDenied(_))
        ));
    }
    assert_eq!(w.rows("memories", "id", adas).await, 1);
    // Two changes by each of the two, every refusal on the audit trail.
    assert_eq!(w.audited(AuditOutcome::Denied).await, 4);

    // Forgetting Ada's memory leaves Bob's.
    w.core
        .employee_memory_forget_all(&w.owner, ada)
        .await
        .unwrap();
    assert_eq!(w.rows("memories", "id", bobs).await, 1);
    assert_eq!(
        w.core.employee_memory(&w.owner, bob).await.unwrap().total,
        1
    );

    // The two refused changes were authorised, then failed; three in all were allowed.
    assert_eq!(w.audited(AuditOutcome::Failed).await, 2);
    assert_eq!(w.audited(AuditOutcome::Allowed).await, 3);
}

#[tokio::test]
async fn only_the_owner_or_a_manager_of_the_company_may_change_memories() {
    let w = world().await;
    let ada = w.employee("Ada").await;
    let note = w
        .note(ada, "The release branch is cut every second Thursday.")
        .await;
    let elsewhere = w
        .core
        .org
        .create_company(NewCompany::named("Elsewhere"))
        .await
        .unwrap()
        .id;

    // A member of the company and another company's manager are refused.
    let member = w.person("Mel", UserRole::Member, CompanyScope::All).await;
    let outsider = w
        .person("Otto", UserRole::Manager, CompanyScope::only([elsewhere]))
        .await;
    for who in [&member, &outsider] {
        let edit = MemoryEdit {
            title: None,
            content: Some("The release branch is never cut.".into()),
        };
        assert!(
            w.core
                .employee_memory_update(who, ada, note, edit)
                .await
                .is_err()
        );
        assert!(w.core.employee_memory_delete(who, ada, note).await.is_err());
        assert!(w.core.employee_memory_forget_all(who, ada).await.is_err());
    }
    // Nor can another company's manager read them.
    assert!(matches!(
        w.core.employee_memory(&outsider, ada).await,
        Err(CoreError::PermissionDenied(_))
    ));
    let kept = w.core.employee_memory(&w.owner, ada).await.unwrap();
    assert_eq!((kept.total, kept.items[0].version), (1, 1));
    assert_eq!(w.audited(AuditOutcome::Allowed).await, 0);
    assert_eq!(w.audited(AuditOutcome::Denied).await, 6);

    // The company's own manager may.
    let manager = w
        .person("Mona", UserRole::Manager, CompanyScope::only([w.company]))
        .await;
    w.core
        .employee_memory_delete(&manager, ada, note)
        .await
        .unwrap();
    assert_eq!(w.stored_anywhere(note).await, 0);
    assert_eq!(w.audited(AuditOutcome::Allowed).await, 1);
}
