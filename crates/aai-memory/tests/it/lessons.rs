//! Lessons: reserved kind, provenance, de-duplication, cap, switch.

use crate::{note, service};
use aai_core::id::{EmployeeId, TaskId};
use aai_memory::{
    Kind, LessonOutcome, LessonReviewer, LessonSignal, MemoryError, MemoryPatch, NewLesson, Scope,
};

fn lesson(employee: EmployeeId, content: &str, task: TaskId) -> NewLesson {
    NewLesson {
        employee,
        signal: LessonSignal::SentBack,
        title: String::new(),
        content: content.into(),
        task: Some(task),
        decision_ref: Some(format!("seq-{task}")),
        reviewer: LessonReviewer::Owner,
        note: Some(content.into()),
        importance: 0.7,
        tags: vec![],
    }
}

#[tokio::test]
async fn the_generic_write_path_refuses_lessons() {
    let (_db, svc) = service().await;
    let e = EmployeeId::new();
    let err = svc
        .remember(note(
            Scope::Employee(e),
            Kind::Lesson,
            "Always add tests for the error path",
        ))
        .await
        .unwrap_err();
    assert!(matches!(err, MemoryError::Invalid(_)), "{err:?}");
    assert!(svc.lessons(e).await.unwrap().is_empty());

    // Nor can an existing memory be turned into one.
    let m = crate::create(
        &svc,
        note(
            Scope::Employee(e),
            Kind::Fact,
            "The parser lives in crates/parse",
        ),
    )
    .await;
    let err = svc
        .update(
            m.id,
            MemoryPatch {
                kind: Some(Kind::Lesson),
                ..Default::default()
            },
        )
        .await
        .unwrap_err();
    assert!(matches!(err, MemoryError::Invalid(_)));
}

#[tokio::test]
async fn near_identical_lessons_merge_and_count_with_provenance() {
    let (_db, svc) = service().await;
    let e = EmployeeId::new();
    let (t1, t2) = (TaskId::new(), TaskId::new());
    let a = svc
        .record_lesson(lesson(e, "The tests do not cover the error path.", t1), 50)
        .await
        .unwrap();
    assert_eq!(a.outcome, LessonOutcome::Created);
    let b = svc
        .record_lesson(lesson(e, "the tests do not cover the error path", t2), 50)
        .await
        .unwrap();
    assert_eq!(b.outcome, LessonOutcome::Reinforced);
    assert_eq!(b.lesson.memory.id, a.lesson.memory.id);
    assert_eq!(b.lesson.count, 2);
    let tasks: Vec<_> = b.lesson.occurrences.iter().map(|o| o.task).collect();
    assert_eq!(tasks, vec![Some(t1), Some(t2)]);
    assert!(
        b.lesson
            .occurrences
            .iter()
            .all(|o| o.reviewer == LessonReviewer::Owner)
    );

    // The same review decision recorded again changes nothing.
    let c = svc
        .record_lesson(lesson(e, "the tests do not cover the error path", t2), 50)
        .await
        .unwrap();
    assert_eq!(c.outcome, LessonOutcome::AlreadyRecorded);
    assert_eq!(c.lesson.count, 2);
    assert_eq!(svc.lessons(e).await.unwrap().len(), 1);
}

#[tokio::test]
async fn lessons_are_capped_weakest_first_and_scoped_to_their_employee() {
    let (_db, svc) = service().await;
    let (e, other) = (EmployeeId::new(), EmployeeId::new());
    let topics = [
        "Document every public function of the crate",
        "Run the formatter before handing work in",
        "Never leave debugging output in committed code",
        "Check the migration numbering before adding one",
    ];
    // The first is reinforced, so it must survive.
    let strong = svc
        .record_lesson(lesson(e, topics[0], TaskId::new()), 3)
        .await
        .unwrap();
    svc.record_lesson(lesson(e, topics[0], TaskId::new()), 3)
        .await
        .unwrap();
    let mut evicted = Vec::new();
    for t in &topics[1..] {
        let mut l = lesson(e, t, TaskId::new());
        l.signal = LessonSignal::Accepted;
        l.importance = 0.3;
        evicted.extend(svc.record_lesson(l, 3).await.unwrap().evicted);
    }
    let kept = svc.lessons(e).await.unwrap();
    assert_eq!(kept.len(), 3);
    assert_eq!(evicted.len(), 1);
    assert_eq!(kept[0].memory.id, strong.lesson.memory.id);
    assert!(svc.lessons(other).await.unwrap().is_empty());

    // Another employee cannot delete it, its owner can.
    assert!(!svc.forget_lesson(other, kept[0].memory.id).await.unwrap());
    assert!(svc.forget_lesson(e, kept[0].memory.id).await.unwrap());
    assert_eq!(svc.lessons(e).await.unwrap().len(), 2);
}

#[tokio::test]
async fn relevant_lessons_come_first_then_the_strongest() {
    let (_db, svc) = service().await;
    let e = EmployeeId::new();
    svc.record_lesson(
        lesson(e, "SQL migrations must be append-only", TaskId::new()),
        50,
    )
    .await
    .unwrap();
    svc.record_lesson(
        lesson(
            e,
            "The tokenizer must handle unterminated strings",
            TaskId::new(),
        ),
        50,
    )
    .await
    .unwrap();
    let ranked = svc
        .lessons_for(e, "Fix the tokenizer for strings", 5)
        .await
        .unwrap();
    assert_eq!(ranked.len(), 2);
    assert!(ranked[0].lesson.memory.content.contains("tokenizer"));
    assert!(ranked[0].score.is_some());
}

#[tokio::test]
async fn learning_is_on_by_default_and_can_be_switched_off() {
    let (_db, svc) = service().await;
    let e = EmployeeId::new();
    assert!(svc.learning_enabled(e).await.unwrap());
    svc.set_learning_enabled(e, false, "the owner")
        .await
        .unwrap();
    assert!(!svc.learning_enabled(e).await.unwrap());
    svc.set_learning_enabled(e, true, "the owner")
        .await
        .unwrap();
    assert!(svc.learning_enabled(e).await.unwrap());
}
