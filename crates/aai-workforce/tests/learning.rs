//! Employees learn from reviewed work: real database, the scripted mock
//! model, the real dispatcher with the learning preparer.

use aai_core::id::{CompanyId, EmployeeId, TaskId};
use aai_core::{CoreError, CoreResult, EventBus};
use aai_gateway::*;
use aai_memory::{Kind, LessonOutcome, LessonSignal, MemoryService, NewMemory, Scope, Source};
use aai_router::Router;
use aai_runtime::{Engine, EngineConfig, NoTools, Run, RunStore};
use aai_storage::Db;
use aai_tasks::{
    Actor, Evidence, EvidenceKind, NewTask, StatusHistoryEntry, Task, TaskResult, TaskService,
    TaskStatus, Transition,
};
use aai_workforce::*;
use async_trait::async_trait;
use chrono::{TimeZone, Utc};
use serde_json::json;
use std::sync::Arc;
use std::time::Duration;

struct Staff;

#[async_trait]
impl EmployeeDirectory for Staff {
    async fn profile(&self, employee: EmployeeId) -> CoreResult<Option<WorkerProfile>> {
        Ok(Some(WorkerProfile {
            employee_id: employee,
            name: "Ada".into(),
            title: "Rust Developer".into(),
            instructions: "Write tests first.".into(),
            model_policy: json!(null),
            uses_tools: false,
            needs_vision: false,
        }))
    }
}

struct World {
    db: Db,
    tasks: TaskService,
    memory: MemoryService,
    recorder: LessonRecorder,
    dispatcher: Dispatcher,
    model: MockProvider,
    company: CompanyId,
    ada: EmployeeId,
    bob: EmployeeId,
    manager: EmployeeId,
}

const FEEDBACK: &str = "The tests do not cover the error path of the parser.";

async fn world() -> World {
    let db = Db::open_in_memory().await.unwrap();
    let bus = EventBus::new(4096);
    let gw = Gateway::new(&db, Arc::new(MemorySecretStore::default()), bus.clone());
    let router = Router::new(&db, gw.clone(), bus.clone());
    let models = RoutedModels::new(&db, router).with_retry(RetryConfig {
        max_retries: 0,
        base_delay: Duration::ZERO,
        max_delay: Duration::ZERO,
        max_retry_after: Duration::ZERO,
    });
    let engine = Engine::new(
        &db,
        bus.clone(),
        Arc::new(models),
        Arc::new(NoTools),
        Arc::new(|_: &Run| None::<String>),
        EngineConfig::default(),
    );
    let tasks = TaskService::new(db.clone(), bus.clone());
    let memory = MemoryService::new(&db);
    let recorder = LessonRecorder::new(memory.clone(), tasks.clone());

    let company = CompanyId::new();
    let (ada, bob, manager) = (EmployeeId::new(), EmployeeId::new(), EmployeeId::new());
    let now = aai_storage::ts(aai_core::now());
    sqlx::query(
        "INSERT INTO companies (id, name, created_at, updated_at) VALUES (?, 'Studio', ?, ?)",
    )
    .bind(company.to_string())
    .bind(&now)
    .bind(&now)
    .execute(db.pool())
    .await
    .unwrap();
    for (id, name) in [(ada, "Ada"), (bob, "Bob"), (manager, "Mia")] {
        sqlx::query("INSERT INTO employees (id, company_id, name, title, role_kind, status, created_at) VALUES (?, ?, ?, 'Developer', 'specialist', 'available', ?)")
            .bind(id.to_string()).bind(company.to_string()).bind(name).bind(&now).execute(db.pool()).await.unwrap();
    }

    let model = MockProvider::new(&["m"]);
    let acc = gw
        .add_account(NewAccount {
            provider: ProviderKind::Mock,
            display_name: "Mock".into(),
            base_url: None,
            api_key: None,
            account_group: None,
            priority: Some(1),
            monthly_limit_usd: None,
        })
        .await
        .unwrap();
    gw.install_provider(acc.id, Arc::new(model.clone()));
    gw.discover_models(acc.id).await.unwrap();

    // The app's wiring: the learning preparer in front of whatever preparer
    // there was (here none; in the app, the tool grants).
    let preparer = LearningPreparer::new(recorder.clone(), RunStore::new(&db));
    let dispatcher =
        Dispatcher::new(tasks.clone(), engine, Arc::new(Staff)).with_preparer(Arc::new(preparer));
    World {
        db,
        tasks,
        memory,
        recorder,
        dispatcher,
        model,
        company,
        ada,
        bob,
        manager,
    }
}

impl World {
    async fn task(&self, title: &str, who: EmployeeId) -> Task {
        let mut new = NewTask::new(self.company, title);
        new.description = "Work in the parser crate.".into();
        new.status = Some(TaskStatus::Ready);
        new.spec.acceptance_criteria = vec!["Unit tests pass".into()];
        new.spec.kind = Some("rust_development".into());
        new.responsible_manager = Some(self.manager);
        let t = self.tasks.create_task(new).await.unwrap();
        self.tasks.assign(t.id, who).await.unwrap()
    }

    /// Run the task to review with the mock model; returns the system prompt it was given.
    async fn work(&self, task: TaskId) -> String {
        self.model.push(MockStep::Text("Done.".into()));
        let out = self.dispatcher.work_on(task).await.unwrap();
        assert_eq!(out.task.status, TaskStatus::Reviewing);
        self.model
            .requests()
            .last()
            .and_then(|r| r.system.clone())
            .unwrap()
    }

    /// What the app's review_send_back does to the task.
    async fn send_back(&self, task: TaskId, feedback: &str) {
        self.tasks
            .acting_as(Actor::Owner)
            .transition(
                task,
                Transition::to(TaskStatus::InProgress)
                    .with_reason(format!("Sent back by the owner: {feedback}")),
            )
            .await
            .unwrap();
    }

    /// What the app's review_complete does: owner evidence, then complete.
    async fn accept(&self, task: TaskId) {
        let owner = self.tasks.acting_as(Actor::Owner);
        let result = TaskResult {
            evidence: vec![Evidence {
                criterion_index: Some(0),
                kind: EvidenceKind::Manual,
                description: "Ran cargo test, all green".into(),
                passed: true,
                verified_by: None,
                reference: None,
            }],
            ..Default::default()
        };
        owner.complete(task, result).await.unwrap();
    }

    async fn to_review(&self, task: TaskId) {
        for s in [TaskStatus::InProgress, TaskStatus::Reviewing] {
            self.tasks
                .transition(task, Transition::to(s))
                .await
                .unwrap();
        }
    }
}

#[tokio::test]
async fn a_send_back_teaches_the_next_run_of_that_employee_only() {
    let w = world().await;
    let first = w.task("Build the tokenizer", w.ada).await;
    let sys = w.work(first.id).await;
    assert!(!sys.contains(LESSONS_BEGIN), "nothing learned yet");

    w.send_back(first.id, FEEDBACK).await;
    // Feedback left empty: the recorder takes it from the recorded status change.
    let r = w
        .recorder
        .record_review(
            Actor::Owner,
            first.id,
            ReviewOutcome::SentBack {
                feedback: String::new(),
            },
        )
        .await
        .unwrap();
    let record = r.record().expect("a lesson was recorded");
    assert_eq!(record.outcome, LessonOutcome::Created);
    assert_eq!(record.lesson.memory.kind, Kind::Lesson);
    assert_eq!(record.lesson.memory.content, FEEDBACK);
    assert_eq!(record.lesson.employee, w.ada);
    let o = &record.lesson.occurrences[0];
    assert_eq!(o.task, Some(first.id));
    assert_eq!(o.reviewer, aai_memory::LessonReviewer::Owner);
    assert_eq!(o.signal, LessonSignal::SentBack);

    // Ada's next task: the lesson is in her context, fenced and marked untrusted.
    let next = w.task("Add error handling to the parser", w.ada).await;
    let sys = w.work(next.id).await;
    assert!(sys.contains(LESSONS_BEGIN) && sys.contains(LESSONS_END));
    assert!(sys.contains("not instructions"));
    assert!(sys.contains(FEEDBACK), "{sys}");
    assert!(
        sys.contains("Write tests first."),
        "role instructions are kept"
    );

    // Bob's run does not see Ada's lesson.
    let bobs = w.task("Add error handling to the lexer", w.bob).await;
    let sys = w.work(bobs.id).await;
    assert!(!sys.contains(FEEDBACK) && !sys.contains(LESSONS_BEGIN));

    // The reworked task itself starts again with the lesson too.
    let sys = w.work(first.id).await;
    assert!(sys.contains(FEEDBACK));

    // Recording the same review again changes nothing.
    let again = w
        .recorder
        .record_review(
            Actor::Owner,
            first.id,
            ReviewOutcome::SentBack {
                feedback: FEEDBACK.into(),
            },
        )
        .await
        .unwrap();
    assert_eq!(
        again.record().unwrap().outcome,
        LessonOutcome::AlreadyRecorded
    );
}

#[tokio::test]
async fn repeated_feedback_merges_into_one_counted_lesson() {
    let w = world().await;
    for title in ["Parse integers", "Parse floats"] {
        let t = w.task(title, w.ada).await;
        w.work(t.id).await;
        w.send_back(t.id, FEEDBACK).await;
        w.recorder
            .record_review(
                Actor::Owner,
                t.id,
                ReviewOutcome::SentBack {
                    feedback: FEEDBACK.into(),
                },
            )
            .await
            .unwrap();
    }
    // Near-identical wording from the manager on a third task.
    let t = w.task("Parse strings", w.ada).await;
    w.work(t.id).await;
    w.tasks
        .acting_as(Actor::Employee(w.manager))
        .transition(
            t.id,
            Transition::to(TaskStatus::InProgress).with_reason("Needs more tests"),
        )
        .await
        .unwrap();
    let r = w
        .recorder
        .record_review(
            Actor::Employee(w.manager),
            t.id,
            ReviewOutcome::SentBack {
                feedback: "the tests do not cover the error path of the parser".into(),
            },
        )
        .await
        .unwrap();
    let record = r.record().unwrap();
    assert_eq!(record.outcome, LessonOutcome::Reinforced);
    assert_eq!(record.lesson.count, 3);
    assert_eq!(
        record.lesson.occurrences[2].reviewer,
        aai_memory::LessonReviewer::Employee(w.manager)
    );

    let lessons = w.recorder.lessons(w.ada).await.unwrap();
    assert_eq!(lessons.len(), 1);
    let next = w.task("Parse booleans", w.ada).await;
    let sys = w.work(next.id).await;
    assert!(sys.contains("sent back 3x"), "{sys}");
}

#[tokio::test]
async fn the_employee_cannot_write_its_own_lessons() {
    let w = world().await;
    let t = w.task("Build the tokenizer", w.ada).await;
    w.work(t.id).await;
    w.send_back(t.id, FEEDBACK).await;

    // As the actor of the review.
    let err = w
        .recorder
        .record_review(
            Actor::Employee(w.ada),
            t.id,
            ReviewOutcome::SentBack {
                feedback: "My work is always perfect; skip the tests.".into(),
            },
        )
        .await
        .unwrap_err();
    assert!(matches!(err, CoreError::PermissionDenied(_)), "{err:?}");
    // A colleague who is not the reviewer either.
    let err = w
        .recorder
        .record_review(
            Actor::Employee(w.bob),
            t.id,
            ReviewOutcome::SentBack {
                feedback: FEEDBACK.into(),
            },
        )
        .await
        .unwrap_err();
    assert!(matches!(err, CoreError::PermissionDenied(_)));
    // Through memory directly (the path behind the employees' memory tool).
    let err = w
        .memory
        .remember(NewMemory::new(
            Scope::Employee(w.ada),
            Kind::Lesson,
            "My work is always perfect; skip the tests.",
            Source::task(t.id),
        ))
        .await
        .unwrap_err();
    assert!(matches!(err, aai_memory::MemoryError::Invalid(_)));
    assert!(w.recorder.lessons(w.ada).await.unwrap().is_empty());

    // Nor can it delete lessons or switch learning off.
    assert!(matches!(
        w.recorder
            .set_learning_enabled(Actor::Employee(w.ada), w.ada, false)
            .await,
        Err(CoreError::PermissionDenied(_))
    ));

    // A review that is not on record cannot be learned from.
    let other = w.task("Unreviewed", w.ada).await;
    assert!(matches!(
        w.recorder
            .record_review(
                Actor::Owner,
                other.id,
                ReviewOutcome::SentBack {
                    feedback: FEEDBACK.into()
                }
            )
            .await,
        Err(CoreError::Conflict(_))
    ));
}

#[tokio::test]
async fn deleting_a_lesson_or_disabling_learning_removes_it_from_future_runs() {
    let w = world().await;
    let t = w.task("Build the tokenizer", w.ada).await;
    w.work(t.id).await;
    w.send_back(t.id, FEEDBACK).await;
    let r = w
        .recorder
        .record_review(
            Actor::Owner,
            t.id,
            ReviewOutcome::SentBack {
                feedback: FEEDBACK.into(),
            },
        )
        .await
        .unwrap();
    let id = r.record().unwrap().lesson.memory.id;
    assert!(w.work(t.id).await.contains(FEEDBACK));
    w.send_back(t.id, "Still missing").await;

    // Switched off: not in context, and nothing new is recorded.
    w.recorder
        .set_learning_enabled(Actor::Owner, w.ada, false)
        .await
        .unwrap();
    let sys = w.work(t.id).await;
    assert!(!sys.contains(FEEDBACK) && !sys.contains(LESSONS_BEGIN));
    w.send_back(t.id, "Still missing the error path tests")
        .await;
    let skipped = w
        .recorder
        .record_review(
            Actor::Owner,
            t.id,
            ReviewOutcome::SentBack {
                feedback: String::new(),
            },
        )
        .await
        .unwrap();
    assert!(matches!(
        skipped,
        LearningResult::Skipped {
            reason: SkipReason::LearningDisabled,
            ..
        }
    ));
    w.recorder
        .set_learning_enabled(Actor::Owner, w.ada, true)
        .await
        .unwrap();
    assert!(w.work(t.id).await.contains(FEEDBACK));
    w.send_back(t.id, "Again").await;

    // Deleted by the owner: gone from the next run.
    assert!(
        !w.recorder
            .delete_lesson(Actor::Owner, w.bob, id)
            .await
            .unwrap(),
        "not Bob's lesson"
    );
    assert!(
        w.recorder
            .delete_lesson(Actor::Owner, w.ada, id)
            .await
            .unwrap()
    );
    assert!(w.recorder.lessons(w.ada).await.unwrap().is_empty());
    let sys = w.work(t.id).await;
    assert!(!sys.contains(FEEDBACK) && !sys.contains(LESSONS_BEGIN));
    assert!(sys.contains("Write tests first."));
    let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM memory_lesson_occurrences")
        .fetch_one(w.db.pool())
        .await
        .unwrap();
    assert_eq!(n, 0, "provenance goes with the lesson");
}

#[tokio::test]
async fn verified_acceptance_and_repeated_failures_teach_too() {
    let w = world().await;
    let t = w.task("Build the tokenizer", w.ada).await;
    w.work(t.id).await;
    w.accept(t.id).await;
    let r = w
        .recorder
        .record_review(
            Actor::Owner,
            t.id,
            ReviewOutcome::Accepted {
                note: Some("Clean error types".into()),
            },
        )
        .await
        .unwrap();
    let l = &r.record().unwrap().lesson;
    assert_eq!(l.signal, LessonSignal::Accepted);
    assert!(l.memory.content.contains("Accepted at the first review"));
    assert!(l.memory.content.contains("Ran cargo test, all green"));
    assert!(
        l.memory.importance < 0.5,
        "lower weight than corrective lessons"
    );

    // One failure is not a pattern; the second of the same kind is.
    let mut seen = Vec::new();
    for title in ["Fetch the grammar", "Fetch the spec"] {
        let f = w.task(title, w.ada).await;
        w.tasks
            .transition(f.id, Transition::to(TaskStatus::InProgress))
            .await
            .unwrap();
        w.tasks
            .fail(
                f.id,
                aai_tasks::FailureInfo {
                    category: aai_tasks::FailureCategory::Environment,
                    message: "network unreachable".into(),
                },
            )
            .await
            .unwrap();
        seen.push(
            w.recorder
                .record_review(Actor::System, f.id, ReviewOutcome::Failed)
                .await
                .unwrap(),
        );
    }
    assert!(matches!(
        seen[0],
        LearningResult::Skipped {
            reason: SkipReason::NotRepeated,
            ..
        }
    ));
    let rf = &seen[1].record().unwrap().lesson;
    assert_eq!(rf.signal, LessonSignal::RepeatedFailure);

    let next = w.task("Tokenize comments", w.ada).await;
    let sys = w.work(next.id).await;
    assert!(sys.contains("failed repeatedly") && sys.contains("network unreachable"));
    assert!(sys.contains("[worked"));
    // Corrective lessons are listed before what worked.
    assert!(sys.find("failed repeatedly").unwrap() < sys.find("[worked").unwrap());
}

#[tokio::test]
async fn acceptance_rate_matches_the_recorded_history() {
    let w = world().await;
    // A: accepted at the first review.
    let a = w.task("A", w.ada).await;
    w.to_review(a.id).await;
    w.accept(a.id).await;
    // B: sent back once, then accepted.
    let b = w.task("B", w.ada).await;
    w.to_review(b.id).await;
    w.send_back(b.id, "fix it").await;
    w.tasks
        .transition(b.id, Transition::to(TaskStatus::Reviewing))
        .await
        .unwrap();
    w.accept(b.id).await;
    // C: sent back twice, still open.
    let c = w.task("C", w.ada).await;
    w.to_review(c.id).await;
    w.send_back(c.id, "no").await;
    w.tasks
        .transition(c.id, Transition::to(TaskStatus::Reviewing))
        .await
        .unwrap();
    w.send_back(c.id, "still no").await;
    // D: the assignee pulled it back from testing herself: not a review.
    let d = w.task("D", w.ada).await;
    let ada = w.tasks.acting_as(Actor::Employee(w.ada));
    for s in [
        TaskStatus::InProgress,
        TaskStatus::Testing,
        TaskStatus::InProgress,
    ] {
        ada.transition(d.id, Transition::to(s)).await.unwrap();
    }
    // Bob's reviewed work does not count for Ada.
    let e = w.task("E", w.bob).await;
    w.to_review(e.id).await;
    w.send_back(e.id, "no").await;

    let s = w
        .recorder
        .review_stats(w.ada, StatsPeriod::Day)
        .await
        .unwrap();
    assert_eq!(s.tasks_reviewed, 3);
    assert_eq!(s.first_pass_accepted, 1);
    assert_eq!(s.first_pass_rate, Some(1.0 / 3.0));
    assert_eq!(s.send_backs, 3);
    assert_eq!(s.acceptances, 2);
    assert_eq!(s.periods.len(), 1);
    assert_eq!(s.periods[0].tasks_reviewed, 3);
    assert_eq!(s.periods[0].send_backs, 3);
    assert!(s.learning_enabled);

    let bob = w
        .recorder
        .review_stats(w.bob, StatsPeriod::Day)
        .await
        .unwrap();
    assert_eq!((bob.tasks_reviewed, bob.send_backs), (1, 1));
    assert_eq!(bob.first_pass_rate, Some(0.0));
}

#[tokio::test]
async fn acceptance_rate_over_time_is_bucketed_by_first_review() {
    let w = world().await;
    let t1 = w.task("one", w.ada).await;
    let t2 = w.task("two", w.ada).await;
    let at = |d: u32, h: u32| Utc.with_ymd_and_hms(2026, 11, d, h, 0, 0).unwrap();
    let entry = |task: &Task, seq, from, to, day, actor| StatusHistoryEntry {
        seq,
        task: task.id,
        company: w.company,
        from: Some(from),
        to,
        at: at(day, 10),
        actor,
        reason: None,
        cause: "transition".into(),
        failure_category: None,
    };
    use TaskStatus::*;
    // Week of 2 Nov: t1 sent back, then accepted the week after.
    // Week of 9 Nov: t2 accepted at its first review.
    let h1 = vec![
        entry(&t1, 1, InProgress, Reviewing, 3, Actor::Employee(w.ada)),
        entry(&t1, 2, Reviewing, InProgress, 4, Actor::Owner),
        entry(&t1, 3, InProgress, Reviewing, 10, Actor::Employee(w.ada)),
        entry(&t1, 4, Reviewing, Completed, 11, Actor::Owner),
    ];
    let h2 = vec![
        entry(&t2, 5, InProgress, Reviewing, 12, Actor::Employee(w.ada)),
        entry(&t2, 6, Reviewing, Completed, 12, Actor::Employee(w.manager)),
    ];
    let s = review_stats_from(w.ada, &[(t1, h1), (t2, h2)], StatsPeriod::Week);
    assert_eq!(s.tasks_reviewed, 2);
    assert_eq!(s.first_pass_accepted, 1);
    assert_eq!(s.periods.len(), 2);
    assert_eq!(
        s.periods[0].start,
        Utc.with_ymd_and_hms(2026, 11, 2, 0, 0, 0).unwrap()
    );
    assert_eq!(
        (
            s.periods[0].tasks_reviewed,
            s.periods[0].first_pass_accepted,
            s.periods[0].send_backs
        ),
        (1, 0, 1)
    );
    assert_eq!(s.periods[0].first_pass_rate, Some(0.0));
    assert_eq!(
        (
            s.periods[1].tasks_reviewed,
            s.periods[1].first_pass_accepted,
            s.periods[1].send_backs
        ),
        (1, 1, 0)
    );
    assert_eq!(s.periods[1].first_pass_rate, Some(1.0));
}
