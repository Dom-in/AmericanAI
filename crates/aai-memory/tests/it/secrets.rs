//! What an employee or a review writes never puts a secret into the
//! database: known formats are refused, probable secrets are hidden.

use crate::{count, create, employee, note, service};
use aai_core::id::{EmployeeId, TaskId};
use aai_memory::{
    Kind, LessonReviewer, LessonSignal, MemoryError, MemoryPatch, NewLesson, RejectReason, Source,
};

const PASSWORD: &str = "correcthorsebattery";

fn refused<T: std::fmt::Debug>(r: Result<T, MemoryError>) {
    let e = r.unwrap_err();
    assert!(
        matches!(e, MemoryError::Rejected(RejectReason::ContainsSecret(_))),
        "{e:?}"
    );
}

/// No stored text of any memory table holds the password.
async fn assert_nowhere(db: &aai_storage::Db) {
    for sql in [
        "SELECT COUNT(*) FROM memories WHERE title || content || tags || source LIKE '%correcthorse%'",
        "SELECT COUNT(*) FROM memory_versions WHERE title || content LIKE '%correcthorse%'",
        "SELECT COUNT(*) FROM memory_lesson_occurrences WHERE note LIKE '%correcthorse%'",
        "SELECT COUNT(*) FROM memories_fts WHERE memories_fts MATCH 'correcthorsebattery'",
    ] {
        assert_eq!(count(db, sql).await, 0, "{sql}");
    }
}

#[tokio::test]
async fn a_named_password_is_hidden_in_memories_edits_and_quotes() {
    let (db, svc) = service().await;
    let mut new = note(
        employee(),
        Kind::Fact,
        &format!("Staging database: user admin, password: {PASSWORD}, port 5433."),
    );
    new.source = Source::user("chat").with_quote(format!("password={PASSWORD}"));
    let m = create(&svc, new).await;
    assert_eq!(
        m.content,
        "Staging database: user admin, password: [redacted], port 5433."
    );

    let edited = svc
        .update(
            m.id,
            MemoryPatch {
                content: Some(format!(
                    "The staging passphrase is set: passphrase={PASSWORD}"
                )),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert!(edited.content.ends_with("passphrase=[redacted]"));
    assert_nowhere(&db).await;
}

#[tokio::test]
async fn a_token_in_a_tag_is_refused() {
    let (db, svc) = service().await;
    let token = "AKIAIOSFODNN7EXAMPLE";
    let text = "Deployments use the shared build account.";
    refused(
        svc.remember(note(employee(), Kind::Fact, text).tags([token]))
            .await,
    );
    let m = create(&svc, note(employee(), Kind::Fact, text)).await;
    refused(
        svc.update(
            m.id,
            MemoryPatch {
                tags: Some(vec![token.into()]),
                ..Default::default()
            },
        )
        .await,
    );
    assert_eq!(count(&db, "SELECT COUNT(*) FROM memories").await, 1);
}

#[tokio::test]
async fn a_lesson_keeps_the_feedback_without_the_password() {
    let (db, svc) = service().await;
    let feedback = format!("Do not print the login. password: {PASSWORD} was in the log.");
    let lesson = |text: &str| NewLesson {
        employee: EmployeeId::new(),
        signal: LessonSignal::SentBack,
        title: format!("Sent back: {text}"),
        content: text.into(),
        task: Some(TaskId::new()),
        decision_ref: Some("1".into()),
        reviewer: LessonReviewer::Owner,
        note: Some(text.into()),
        importance: 0.7,
        tags: vec![],
    };
    let r = svc.record_lesson(lesson(&feedback), 10).await.unwrap();
    assert!(r.lesson.memory.content.contains("password: [redacted]"));
    assert_nowhere(&db).await;
    refused(
        svc.record_lesson(
            lesson("Rotate the hook secret whsec_AbCdEf0123456789AbCd at once."),
            10,
        )
        .await,
    );
}

#[tokio::test]
async fn an_import_cannot_bring_secrets_in_through_history_or_tags() {
    let (_db, svc) = service().await;
    let m = create(
        &svc,
        note(
            employee(),
            Kind::Fact,
            "The release train leaves on Thursdays.",
        ),
    )
    .await;
    svc.update(
        m.id,
        MemoryPatch {
            content: Some("The release train leaves on Fridays.".into()),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let clean = svc.export_all().await.unwrap();

    let mut doc = clean.clone();
    doc.memories[0].history[0].content = "key AKIAIOSFODNN7EXAMPLE".into();
    let (_db, target) = service().await;
    let report = target.import(&doc).await.unwrap();
    assert_eq!((report.created, report.rejected.len()), (0, 1));

    let mut doc = clean;
    doc.memories[0].history[0].content = format!("password: {PASSWORD}");
    let (db, target) = service().await;
    assert_eq!(target.import(&doc).await.unwrap().created, 1);
    assert_nowhere(&db).await;
}
