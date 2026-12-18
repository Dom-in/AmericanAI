//! Task discussions stay inside their company.

use crate::common::{Harness, emp};
use aai_comms::{CommsError, InboxFilter, MessagePayload, NewMessage, Participant, SearchQuery};
use aai_core::id::{CompanyId, TaskId};

fn denied<T: std::fmt::Debug>(r: Result<T, CommsError>) -> bool {
    matches!(r, Err(CommsError::PermissionDenied(_)))
}

#[tokio::test]
async fn task_discussions_record_their_company() {
    let h = Harness::new().await;
    let (worker_id, worker) = emp();
    let other = CompanyId::new();

    // Compatibility path: the task's company is looked up, not left empty.
    let task = TaskId::new();
    h.comms
        .comment_on_task(task, worker, "starting", MessagePayload::Chat)
        .await
        .unwrap();
    let ch = h.comms.find_task_channel(task).await.unwrap().unwrap();
    assert_eq!(ch.company_id, Some(h.dir.home));

    // Explicit path.
    let placed = TaskId::new();
    h.dir.place_task(placed, Some(other));
    let foreign_emp = emp();
    h.dir.place_employee(foreign_emp.0, Some(other));
    h.comms
        .comment_on_task_in(placed, other, foreign_emp.1, "hi", MessagePayload::Chat)
        .await
        .unwrap();
    assert_eq!(
        h.comms
            .find_task_channel(placed)
            .await
            .unwrap()
            .unwrap()
            .company_id,
        Some(other)
    );
    // A company contradicting the task's is refused.
    assert!(denied(
        h.comms
            .comment_on_task_in(TaskId::new(), other, worker, "x", MessagePayload::Chat)
            .await
    ));

    // Escalations create the discussion under the escalating employee's company.
    let escalated = TaskId::new();
    h.dir.place_task(escalated, None);
    h.comms
        .escalate(worker_id, "stuck", Some(escalated))
        .await
        .unwrap();
    assert_eq!(
        h.comms
            .find_task_channel(escalated)
            .await
            .unwrap()
            .unwrap()
            .company_id,
        Some(h.dir.home)
    );
}

#[tokio::test]
async fn employees_of_another_company_cannot_read_or_post() {
    let h = Harness::new().await;
    let (_, worker) = emp();
    let (stranger_id, stranger) = emp();
    h.dir.place_employee(stranger_id, Some(CompanyId::new()));
    let task = TaskId::new();
    let msg = h
        .comms
        .comment_on_task(task, worker, "secret plan", MessagePayload::Chat)
        .await
        .unwrap();
    let ch = h.comms.find_task_channel(task).await.unwrap().unwrap();

    assert!(denied(
        h.comms
            .list_messages(ch.id, stranger, Default::default())
            .await
    ));
    assert!(denied(h.comms.get_message(msg.id, stranger).await));
    assert!(denied(
        h.comms
            .post(NewMessage::chat(ch.id, stranger, "let me in"))
            .await
    ));
    assert!(denied(
        h.comms
            .comment_on_task(task, stranger, "let me in", MessagePayload::Chat)
            .await
    ));
    assert!(
        !h.comms.is_member(ch.id, stranger).await.unwrap(),
        "a refused post joins nobody"
    );
    // ... cannot be pulled in by a mention (the mention is dropped, the
    // post goes through) ...
    let outcome = h
        .comms
        .post_with_outcome(NewMessage::chat(ch.id, worker, "fyi").mention(stranger_id))
        .await
        .unwrap();
    assert_eq!(
        outcome.dropped_mentions,
        vec![aai_comms::DroppedMention {
            employee: stranger_id,
            reason: aai_comms::MentionDropReason::OtherCompany
        }]
    );
    assert_eq!(h.comms.inbox_count(stranger).await.unwrap(), 0);
    assert!(!h.comms.is_member(ch.id, stranger).await.unwrap());
    // ... and search does not reach it.
    let found = h
        .comms
        .search(
            stranger,
            &SearchQuery {
                text: "secret".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert!(found.is_empty());
    let found = h
        .comms
        .search(
            worker,
            &SearchQuery {
                text: "secret".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(found.len(), 1);

    // The owner reads every company's discussions; colleagues still can.
    h.comms
        .list_messages(ch.id, Participant::Owner, Default::default())
        .await
        .unwrap();
    let (_, colleague) = emp();
    h.comms
        .list_messages(ch.id, colleague, Default::default())
        .await
        .unwrap();
    assert!(
        h.comms
            .inbox(colleague, &InboxFilter::default())
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn escalating_about_a_foreign_task_is_refused() {
    let h = Harness::new().await;
    let (stranger_id, _) = emp();
    h.dir.place_employee(stranger_id, Some(CompanyId::new()));
    let task = TaskId::new();
    assert!(denied(
        h.comms.escalate(stranger_id, "help", Some(task)).await
    ));
    assert!(h.comms.find_task_channel(task).await.unwrap().is_none());
}

#[tokio::test]
async fn unknown_companies_fail_closed_and_legacy_discussions_are_adopted() {
    let h = Harness::new().await;
    let (worker_id, worker) = emp();
    let task = TaskId::new();
    h.dir.place_task(task, None);
    // Nobody knows the task's company: the owner may still use it, employees not.
    let ch = h.comms.task_channel(task).await.unwrap();
    assert_eq!(ch.company_id, None);
    h.comms
        .post(NewMessage::chat(ch.id, Participant::Owner, "note"))
        .await
        .unwrap();
    assert!(denied(
        h.comms
            .post(NewMessage::chat(ch.id, worker, "can I?"))
            .await
    ));
    // Once the company is given, it is recorded and colleagues get in.
    let adopted = h.comms.task_channel_for(task, h.dir.home).await.unwrap();
    assert_eq!((adopted.id, adopted.company_id), (ch.id, Some(h.dir.home)));
    h.comms
        .post(NewMessage::chat(ch.id, worker, "now I can"))
        .await
        .unwrap();
    // A recorded company cannot be changed by a later caller.
    assert!(denied(
        h.comms.task_channel_for(task, CompanyId::new()).await
    ));

    // An employee of unknown company is refused, too.
    h.dir.place_employee(worker_id, None);
    assert!(denied(
        h.comms
            .post(NewMessage::chat(ch.id, worker, "who am I"))
            .await
    ));
}
