//! Messages the employee has not read: kept in order, changed or removed
//! until they are read, and held by every kind of stop. Mock provider only.

mod chat_world;

use aai_app::team_chat::{ChatPage, HoldCause, MessageDelivery};
use aai_comms::Page;
use aai_core::CoreError;
use aai_core::id::EmployeeId;
use aai_gateway::MockStep;
use aai_security::{Actor, AuditOutcome, AuditQuery};
use chat_world::*;
use serde_json::json;
use std::sync::atomic::Ordering;

/// A reply is being written, and two more messages wait for its next step.
async fn writing(w: &World, ada: EmployeeId) -> [aai_comms::Message; 2] {
    w.mock.push(call("fs_list", json!({"path": "."})));
    w.shut.store(true, Ordering::SeqCst);
    w.say(ada, "Look around").await;
    w.model_called(0).await;
    let one = w.say(ada, "First follow-up").await;
    let two = w.say(ada, "Second follow-up").await;
    w.until(ada, |p| p.queue.len() == 2 && in_run(p)).await;
    [one, two]
}

/// What the audit has on record about changes to queued messages.
async fn changes(w: &World) -> Vec<serde_json::Value> {
    let q = AuditQuery {
        action: Some("employee.message".into()),
        outcome: Some(AuditOutcome::Allowed),
        ..Default::default()
    };
    let audit = w.core.security.audit().query(&q).await.unwrap().entries;
    audit
        .into_iter()
        .map(|a| a.details)
        .filter(|d| d["change"] == "edit" || d["change"] == "remove")
        .collect()
}

fn in_run(p: &ChatPage) -> bool {
    p.queue.iter().all(|q| q.state == MessageDelivery::NextStep)
}

#[tokio::test]
async fn follow_ups_go_out_in_order_and_can_be_changed_until_read() {
    let w = world().await;
    let ada = w.hire("Ada").await;
    let [one, two] = writing(&w, ada).await;
    let bodies = |p: &ChatPage| -> Vec<String> { p.queue.iter().map(|q| q.body.clone()).collect() };
    assert_eq!(
        bodies(&w.page(ada).await),
        ["First follow-up", "Second follow-up"]
    );
    let edited = w
        .core
        .team_chat_edit(&w.owner, ada, one.id, "  First, corrected ")
        .await
        .unwrap();
    assert_eq!(edited.body, "First, corrected");
    assert!(edited.edited_at.is_some());
    assert_eq!(
        bodies(&w.page(ada).await),
        ["First, corrected", "Second follow-up"],
        "it keeps its place"
    );

    w.open();
    let page = w.until(ada, |p| p.messages.len() == 4).await;
    assert!(page.queue.is_empty());
    assert!(!w.model_saw("First follow-up"), "the old text was not read");
    let last = w.mock.requests().pop().unwrap();
    let text: String = last.messages.iter().map(|m| m.text() + "\n").collect();
    let at = |s: &str| text.find(s).unwrap_or_else(|| panic!("{s} not in {text}"));
    assert!(at("First, corrected") < at("Second follow-up"));
    assert_eq!(w.runs().await, 1);

    // Read: it stays as it was read.
    for r in [
        w.core
            .team_chat_edit(&w.owner, ada, two.id, "Never mind")
            .await
            .map(|_| ()),
        w.core.team_chat_remove(&w.owner, ada, two.id).await,
    ] {
        assert!(
            matches!(&r, Err(CoreError::Conflict(m)) if m.contains("already read")),
            "{r:?}"
        );
    }
    // Only the edit that was made is on record, and without its words.
    let changes = changes(&w).await;
    assert_eq!(changes.len(), 1, "{changes:?}");
    assert_eq!(changes[0]["change"], "edit");
    assert_eq!(changes[0]["message_id"], json!(one.id));
    assert_eq!(
        changes[0]["text"],
        json!({ "chars": 16 }),
        "only the length, no hash"
    );
    assert!(changes[0].get("body").is_none());
}

#[tokio::test]
async fn a_note_that_cannot_change_is_taken_back_and_sent_again_as_edited() {
    let w = world().await;
    let ada = w.hire("Ada").await;
    let [one, _] = writing(&w, ada).await;
    // The note a run will read cannot be changed, as with a locked or full database.
    aai_storage::sqlx::query(
        "CREATE TRIGGER no_note_change BEFORE UPDATE OF body ON owner_notes \
         BEGIN SELECT RAISE(ABORT, 'database or disk is full'); END",
    )
    .execute(w.core.db.pool())
    .await
    .unwrap();
    let edited = w
        .core
        .team_chat_edit(&w.owner, ada, one.id, "First, said again")
        .await
        .unwrap();
    assert_eq!(edited.body, "First, said again");
    let page = w.page(ada).await;
    let q = page.queue.iter().find(|q| q.message_id == one.id).unwrap();
    assert_eq!(q.body, "First, said again");

    w.open();
    w.until(ada, |p| p.queue.is_empty()).await;
    w.settle().await;
    assert!(
        w.model_saw("First, said again"),
        "it went out again with the new text"
    );
    assert!(
        !w.model_saw("First follow-up"),
        "the old note was taken back"
    );
    let changes = changes(&w).await;
    assert_eq!(changes.len(), 1);
    assert_eq!(
        changes[0]["text"],
        json!({ "chars": 17 }),
        "only the length"
    );
}

/// Make the database refuse `what`, as a locked or full one would. `name` drops it again.
async fn refuse(w: &World, name: &str, what: &str) {
    let sql = format!(
        "CREATE TRIGGER {name} {what} BEGIN SELECT RAISE(ABORT, 'database or disk is full'); END"
    );
    aai_storage::sqlx::query(aai_storage::sqlx::AssertSqlSafe(sql))
        .execute(w.core.db.pool())
        .await
        .unwrap();
}

async fn allow(w: &World, name: &str) {
    let sql = format!("DROP TRIGGER {name}");
    aai_storage::sqlx::query(aai_storage::sqlx::AssertSqlSafe(sql))
        .execute(w.core.db.pool())
        .await
        .unwrap();
}

#[tokio::test]
async fn a_note_that_can_neither_change_nor_go_back_leaves_the_old_text_in_the_chat() {
    let w = world().await;
    let ada = w.hire("Ada").await;
    let [one, _] = writing(&w, ada).await;
    refuse(&w, "no_change", "BEFORE UPDATE OF body ON owner_notes").await;
    refuse(&w, "no_take_back", "BEFORE DELETE ON owner_notes").await;
    let r = w
        .core
        .team_chat_edit(&w.owner, ada, one.id, "Never read")
        .await;
    assert!(r.is_err(), "{r:?}");
    let page = w.page(ada).await;
    let shown = page.messages.iter().find(|m| m.id == one.id).unwrap();
    assert_eq!(
        shown.body, "First follow-up",
        "the chat shows what the run will read"
    );
    assert!(changes(&w).await.is_empty());
    allow(&w, "no_change").await;
    allow(&w, "no_take_back").await;

    w.open();
    w.until(ada, |p| p.queue.is_empty()).await;
    w.settle().await;
    assert!(w.model_saw("First follow-up") && !w.model_saw("Never read"));
}

#[tokio::test]
async fn when_even_the_old_text_cannot_go_back_the_owner_is_told() {
    let w = world().await;
    let ada = w.hire("Ada").await;
    let [one, _] = writing(&w, ada).await;
    refuse(&w, "no_change", "BEFORE UPDATE OF body ON owner_notes").await;
    refuse(&w, "no_take_back", "BEFORE DELETE ON owner_notes").await;
    refuse(
        &w,
        "no_old_text",
        "BEFORE UPDATE OF body ON comms_messages WHEN NEW.body = 'First follow-up'",
    )
    .await;
    let r = w
        .core
        .team_chat_edit(&w.owner, ada, one.id, "Never read")
        .await;
    assert!(r.is_err(), "{r:?}");
    let told = w
        .core
        .notifications
        .list(&aai_comms::NotificationFilter::default())
        .await
        .unwrap();
    assert!(
        told.iter()
            .any(|n| n.title.contains("other words") && n.body.contains(&one.id.to_string())),
        "{told:?}"
    );
}

/// Notes ever made from a text: all of them, and those no run has read yet.
async fn notes_with(w: &World, text: &str) -> (i64, i64) {
    let row: (i64, i64) = aai_storage::sqlx::query_as(
        "SELECT COUNT(*), COALESCE(SUM(status = 'queued'), 0) FROM owner_notes WHERE body LIKE '%' || ? || '%'",
    )
    .bind(text)
    .fetch_one(w.core.db.pool())
    .await
    .unwrap();
    row
}

/// Every note made from a chat message belongs to a message that is with the
/// run, and every message with the run has its note.
async fn notes_match_deliveries(w: &World) {
    let count = |sql: &'static str| async move {
        let n: (i64,) = aai_storage::sqlx::query_as(sql)
            .fetch_one(w.core.db.pool())
            .await
            .unwrap();
        n.0
    };
    let lost = count(
        "SELECT COUNT(*) FROM chat_deliveries d WHERE d.state = 'in_run'
           AND NOT EXISTS (SELECT 1 FROM owner_notes n WHERE n.id = d.note_id)",
    )
    .await;
    let stray = count(
        "SELECT COUNT(*) FROM owner_notes n WHERE n.status = 'queued'
           AND NOT EXISTS (SELECT 1 FROM chat_deliveries d WHERE d.note_id = n.id AND d.state = 'in_run')",
    )
    .await;
    assert_eq!(
        (lost, stray),
        (0, 0),
        "messages without notes, notes without messages"
    );
}

#[tokio::test]
async fn handing_over_is_all_or_none() {
    let w = world().await;
    let ada = w.hire("Ada").await;
    w.mock.push(call("fs_list", json!({"path": "."})));
    w.shut.store(true, Ordering::SeqCst);
    w.say(ada, "Look around").await;
    w.model_called(0).await;
    // The second cannot be marked as with the run: its note must not exist either.
    refuse(
        &w,
        "no_hand_over",
        "BEFORE UPDATE OF state ON chat_deliveries WHEN NEW.state = 'in_run' \
         AND (SELECT body FROM comms_messages WHERE id = OLD.message_id) = 'Second follow-up'",
    )
    .await;
    let one = w.say(ada, "First follow-up").await;
    let two = w.say(ada, "Second follow-up").await;
    w.until(ada, |p| {
        p.queue.len() == 2 && p.queue.iter().any(|q| q.state != MessageDelivery::NextStep)
    })
    .await;
    // The run is still writing, so nothing settles: what is recorded is checked as it stands.
    notes_match_deliveries(&w).await;
    assert_eq!(notes_with(&w, "Second follow-up").await, (0, 0));
    allow(&w, "no_hand_over").await;

    // Sent by hand, each goes once.
    let page = w.page(ada).await;
    if page.queue.iter().any(|q| q.state == MessageDelivery::Held) {
        w.core.team_chat_send_held(&w.owner, ada).await.unwrap();
    }
    w.open();
    w.until(ada, |p| p.queue.is_empty()).await;
    w.settle().await;
    notes_match_deliveries(&w).await;
    assert!(w.model_saw("First follow-up") && w.model_saw("Second follow-up"));
    assert_eq!(notes_with(&w, "First follow-up").await.0, 1, "{}", one.id);
    assert_eq!(notes_with(&w, "Second follow-up").await.0, 1, "{}", two.id);
}

#[tokio::test]
async fn deleting_a_run_leaves_the_messages_handed_to_its_task() {
    let w = world().await;
    let ada = w.hire("Ada").await;
    let [one, two] = writing(&w, ada).await;
    // Chat notes name the task, not a run, so the clean-up of a run cannot take them.
    let named: (i64,) = aai_storage::sqlx::query_as(
        "SELECT COUNT(*) FROM owner_notes WHERE body LIKE '%follow-up%' AND run_id IS NOT NULL",
    )
    .fetch_one(w.core.db.pool())
    .await
    .unwrap();
    assert_eq!(named.0, 0);
    aai_storage::sqlx::query(
        "DELETE FROM agent_runs WHERE task_id = (SELECT task_id FROM chat_deliveries WHERE message_id = ?)",
    )
    .bind(one.id.to_string())
    .execute(w.core.db.pool())
    .await
    .unwrap();
    assert_eq!(notes_with(&w, "follow-up").await, (2, 2));
    notes_match_deliveries(&w).await;
    let ids: Vec<_> = w
        .page(ada)
        .await
        .queue
        .iter()
        .map(|q| q.message_id)
        .collect();
    assert_eq!(
        ids,
        [one.id, two.id],
        "still there, in order, for the next run of the task"
    );
}

#[tokio::test]
async fn the_stop_takes_notes_back_all_or_none() {
    let w = world().await;
    let ada = w.hire("Ada").await;
    let [one, two] = writing(&w, ada).await;
    // The second message cannot be held: neither note may be taken back.
    let sql = format!(
        "BEFORE UPDATE OF state ON chat_deliveries WHEN NEW.state = 'held' AND OLD.message_id = '{}'",
        two.id
    );
    refuse(&w, "no_hold", &sql).await;
    w.core.set_emergency_stop(true).await.unwrap();
    w.open();
    assert!(w.core.wait_for_idle(WAIT).await);
    w.settle().await;
    assert_eq!(
        notes_with(&w, "follow-up").await,
        (2, 2),
        "both still with the run"
    );
    assert!(
        w.page(ada)
            .await
            .queue
            .iter()
            .all(|q| q.state == MessageDelivery::NextStep)
    );

    // At the next start both come back, once each, and stay held.
    allow(&w, "no_hold").await;
    w.core.recover_interrupted_work().await.unwrap();
    let page = w.page(ada).await;
    let ids: Vec<_> = page.queue.iter().map(|q| q.message_id).collect();
    assert_eq!(ids, [one.id, two.id]);
    assert!(page.queue.iter().all(|q| q.state == MessageDelivery::Held));
    assert_eq!(notes_with(&w, "follow-up").await, (0, 0));
    assert!(!w.model_saw("follow-up"));
}

#[tokio::test]
async fn a_removal_that_fails_partway_loses_nothing_and_sends_nothing_twice() {
    let w = world().await;
    let ada = w.hire("Ada").await;
    let [one, _] = writing(&w, ada).await;
    // The note cannot be taken back: nothing changes.
    refuse(
        &w,
        "no_waiting",
        "BEFORE UPDATE OF state ON chat_deliveries WHEN NEW.state = 'waiting'",
    )
    .await;
    assert!(
        w.core
            .team_chat_remove(&w.owner, ada, one.id)
            .await
            .is_err()
    );
    allow(&w, "no_waiting").await;
    assert_eq!(notes_with(&w, "First follow-up").await, (1, 1));
    assert!(w.page(ada).await.messages.iter().any(|m| m.id == one.id));

    // The note is taken back, but the message cannot be removed: it waits again.
    refuse(
        &w,
        "no_removing",
        "BEFORE UPDATE OF deleted_at ON comms_messages",
    )
    .await;
    assert!(
        w.core
            .team_chat_remove(&w.owner, ada, one.id)
            .await
            .is_err()
    );
    allow(&w, "no_removing").await;
    let page = w.page(ada).await;
    assert_eq!(
        page.queue.iter().filter(|q| q.message_id == one.id).count(),
        1
    );
    assert!(
        changes(&w).await.is_empty(),
        "a removal that failed is not on record"
    );

    w.open();
    w.until(ada, |p| p.queue.is_empty()).await;
    w.settle().await;
    assert!(w.model_saw("First follow-up"), "nothing lost");
    let (all, queued) = notes_with(&w, "First follow-up").await;
    assert_eq!((all, queued), (1, 0), "read once, never handed over twice");
}

#[tokio::test]
async fn a_take_back_that_cannot_finish_changes_nothing() {
    let w = world().await;
    let ada = w.hire("Ada").await;
    let [one, _] = writing(&w, ada).await;
    // The note cannot change, and the message cannot be marked as waiting again:
    // taking the note back is one step with that, so it does not happen either.
    refuse(&w, "no_change", "BEFORE UPDATE OF body ON owner_notes").await;
    refuse(
        &w,
        "no_waiting",
        "BEFORE UPDATE OF state ON chat_deliveries WHEN NEW.state = 'waiting'",
    )
    .await;
    let r = w
        .core
        .team_chat_edit(&w.owner, ada, one.id, "First, said again")
        .await;
    assert!(r.is_err(), "{r:?}");
    allow(&w, "no_change").await;
    allow(&w, "no_waiting").await;
    let page = w.page(ada).await;
    let shown = page.messages.iter().find(|m| m.id == one.id).unwrap();
    assert_eq!(
        shown.body, "First follow-up",
        "the chat shows what the run will read"
    );

    w.open();
    w.until(ada, |p| p.queue.is_empty()).await;
    w.settle().await;
    assert!(w.model_saw("First follow-up"), "nothing was lost");
    assert!(!w.model_saw("First, said again"));
}

#[tokio::test]
async fn a_message_whose_note_is_gone_is_not_sent_again_at_the_next_start() {
    let w = world().await;
    let ada = w.hire("Ada").await;
    let [one, _] = writing(&w, ada).await;
    // Its note disappears, as when old runs are cleaned up after reading.
    aai_storage::sqlx::query(
        "DELETE FROM owner_notes WHERE id = (SELECT note_id FROM chat_deliveries WHERE message_id = ?)",
    )
    .bind(one.id.to_string())
    .execute(w.core.db.pool())
    .await
    .unwrap();
    w.core.recover_interrupted_work().await.unwrap();
    w.open();
    w.until(ada, |p| p.messages.len() >= 4).await;
    w.settle().await;
    assert!(
        !w.model_saw("First follow-up"),
        "start-up only takes up what waits; it does not guess that a message was never read"
    );
}

#[tokio::test]
async fn an_edit_the_conversation_refuses_leaves_the_run_the_old_text() {
    let w = world().await;
    let ada = w.hire("Ada").await;
    let [one, _] = writing(&w, ada).await;
    // The conversation refuses changes while it is archived.
    w.core.comms.archive_channel(one.channel_id).await.unwrap();
    let r = w
        .core
        .team_chat_edit(&w.owner, ada, one.id, "Changed meanwhile")
        .await;
    assert!(r.is_err(), "{r:?}");
    w.core
        .comms
        .unarchive_channel(one.channel_id)
        .await
        .unwrap();
    assert_eq!(w.page(ada).await.queue[0].body, "First follow-up");
    assert!(
        changes(&w).await.is_empty(),
        "a refused edit is not on record"
    );

    w.open();
    w.until(ada, |p| p.queue.is_empty()).await;
    w.settle().await;
    assert!(w.model_saw("First follow-up"));
    assert!(
        !w.model_saw("Changed meanwhile"),
        "the run read what the conversation shows"
    );
}

#[tokio::test]
async fn a_removed_message_is_never_read_and_the_change_is_audited() {
    let w = world().await;
    let ada = w.hire("Ada").await;
    let [one, _] = writing(&w, ada).await;
    // One that was spoken: its sound goes at once.
    let recording = aai_app::attachments::AttachmentId::new().to_string();
    sqlx::query(
        "INSERT INTO attachments (id, target_kind, target_id, name, kind, media_type, size_bytes, added_by, created_at)
         VALUES (?, 'employee_message', ?, 'voice-message.wav', 'voice', 'audio/wav', 1, 'owner', ?)",
    )
    .bind(&recording)
    .bind(one.id.to_string())
    .bind(aai_core::now().to_rfc3339())
    .execute(w.core.db.pool())
    .await
    .unwrap();
    let sound = w.dir.path().join(".attachments").join(&recording);
    std::fs::create_dir_all(sound.parent().unwrap()).unwrap();
    std::fs::write(&sound, "x").unwrap();
    w.core
        .team_chat_remove(&w.owner, ada, one.id)
        .await
        .unwrap();
    assert!(!sound.exists());
    let page = w.page(ada).await;
    assert_eq!(page.queue.len(), 1);
    assert!(page.messages.iter().all(|m| m.id != one.id));
    w.open();
    w.until(ada, |p| p.queue.is_empty()).await;
    w.settle().await;
    assert!(w.model_saw("Second follow-up") && !w.model_saw("First follow-up"));

    let changes = changes(&w).await;
    assert!(
        changes
            .iter()
            .any(|d| d["change"] == "remove" && d["message_id"] == json!(one.id))
    );
}

#[tokio::test]
async fn both_stops_hold_the_queue_in_order_and_release_nothing() {
    for emergency in [false, true] {
        let w = world().await;
        let ada = w.hire("Ada").await;
        let [one, two] = writing(&w, ada).await;
        if emergency {
            w.core.set_emergency_stop(true).await.unwrap();
        } else {
            w.core.team_chat_stop(&w.owner, ada).await.unwrap();
        }
        w.open();
        let held = |p: &ChatPage| p.queue.iter().all(|q| q.state == MessageDelivery::Held);
        let page = w.until(ada, held).await;
        let ids: Vec<_> = page.queue.iter().map(|q| q.message_id).collect();
        assert_eq!(ids, [one.id, two.id]);
        assert!(page.queue.iter().all(|q| q.reason.is_some()));
        assert!(w.core.wait_for_idle(WAIT).await);
        if emergency {
            w.core.set_emergency_stop(false).await.unwrap();
        }
        w.settle().await;
        assert!(held(&w.page(ada).await));
        assert!(!w.model_saw("follow-up"), "nothing went out by itself");

        // Changed while held, it stays held until the click.
        w.core
            .team_chat_edit(&w.owner, ada, two.id, "Second, later")
            .await
            .unwrap();
        w.core
            .team_chat_remove(&w.owner, ada, one.id)
            .await
            .unwrap();
        w.settle().await;
        assert!(held(&w.page(ada).await));
        w.mock.push(MockStep::Text("All right.".into()));
        assert_eq!(w.core.team_chat_send_held(&w.owner, ada).await.unwrap(), 1);
        w.until(ada, |p| p.queue.is_empty()).await;
        w.settle().await;
        assert!(w.model_saw("Second, later") && !w.model_saw("First follow-up"));
    }
}

#[tokio::test]
async fn only_the_writer_changes_a_message() {
    let w = world().await;
    let ada = w.hire("Ada").await;
    let bo = w.hire("Bo").await;
    let [one, _] = writing(&w, ada).await;
    for actor in [Actor::System, Actor::Employee(ada)] {
        let r = w.core.team_chat_edit(&actor, ada, one.id, "x").await;
        assert!(r.is_err(), "{actor:?}");
        assert!(w.core.team_chat_remove(&actor, ada, one.id).await.is_err());
    }
    let elsewhere = w.core.team_chat_remove(&w.owner, bo, one.id).await;
    assert!(elsewhere.is_err(), "not in the conversation with Bo");
    w.open();
    w.until(ada, |p| p.queue.is_empty()).await;
    // Nor can an employee's own words be changed.
    let page = w.until(ada, |p| p.messages.len() == 4).await;
    let answer = page.messages.last().unwrap().id;
    let r = w
        .core
        .team_chat_edit(&w.owner, ada, answer, "I agree")
        .await;
    assert!(r.is_err());
    let again = w
        .core
        .team_chat_page(&w.owner, ada, Page::default())
        .await
        .unwrap();
    assert_eq!(again.messages, page.messages);
}

async fn run_sql(w: &World, sql: &str) {
    aai_storage::sqlx::query(aai_storage::sqlx::AssertSqlSafe(sql.to_string()))
        .execute(w.core.db.pool())
        .await
        .unwrap();
}

#[tokio::test]
async fn a_message_held_just_before_the_hand_over_stays_held() {
    let w = world().await;
    let ada = w.hire("Ada").await;
    // The stop lands after the messages were read as waiting and before they
    // are handed over: just as the reply is set up for them.
    run_sql(
        &w,
        "CREATE TRIGGER stop_lands AFTER INSERT ON chat_replies BEGIN
           UPDATE chat_deliveries SET state = 'held', reason = 'stopped', cause = 'emergency_stop'
            WHERE state = 'waiting';
         END",
    )
    .await;
    let hello = w.say(ada, "Hello there").await;
    let page = w
        .until(ada, |p| delivery(p, &hello).0 == MessageDelivery::Held)
        .await;
    assert_eq!(delivery(&page, &hello).1.as_deref(), Some("stopped"));
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    let page = w.page(ada).await;
    assert_eq!(
        delivery(&page, &hello).0,
        MessageDelivery::Held,
        "it stays held"
    );
    assert_eq!(
        notes_with(&w, "Hello there").await,
        (0, 0),
        "no note was left"
    );
    notes_match_deliveries(&w).await;
    assert!(w.mock.requests().is_empty(), "nothing was started");
    assert!(page.replies.is_empty(), "{:?}", page.replies);
}

#[tokio::test]
async fn a_message_taken_back_as_the_run_starts_waiting_is_left_where_it_went() {
    let w = world_with(aai_core::ApprovalPolicy::AlwaysAsk).await;
    let ada = w.hire("Ada").await;
    w.mock
        .push(call("fs_write", json!({"path": "n.txt", "content": "hi"})))
        .push(MockStep::Text("Written.".into()));
    w.shut.store(true, Ordering::SeqCst);
    w.say(ada, "Write n.txt").await;
    w.model_called(0).await;
    let one = w.say(ada, "First follow-up").await;
    let two = w.say(ada, "Second follow-up").await;
    w.until(ada, |p| p.queue.len() == 2 && in_run(p)).await;
    // The first one is taken back just as the run stops to wait for the
    // decision, before its messages are marked as waiting with it.
    run_sql(
        &w,
        "CREATE TRIGGER take_back_lands AFTER UPDATE OF state ON chat_replies
           WHEN NEW.state = 'waiting' BEGIN
           DELETE FROM owner_notes WHERE id = (SELECT d.note_id FROM chat_deliveries d
             JOIN comms_messages m ON m.id = d.message_id WHERE m.body = 'First follow-up');
           UPDATE chat_deliveries SET state = 'held', reason = 'taken back', cause = 'stopped_by_you',
                  note_id = NULL, task_id = NULL, reply_id = NULL
            WHERE message_id = (SELECT id FROM comms_messages WHERE body = 'First follow-up');
         END",
    )
    .await;
    w.open();
    let page = w
        .until(ada, |p| cause(p, &two) == Some(HoldCause::Approval))
        .await;
    assert_eq!(delivery(&page, &one).0, MessageDelivery::Held);
    assert_eq!(delivery(&page, &one).1.as_deref(), Some("taken back"));
    assert_eq!(delivery(&page, &two).0, MessageDelivery::NextStep);
    assert_eq!(notes_with(&w, "First follow-up").await, (0, 0));
    assert_eq!(notes_with(&w, "Second follow-up").await, (1, 1));
    notes_match_deliveries(&w).await;
}
