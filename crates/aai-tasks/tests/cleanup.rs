//! Deleting a single task or employee erases its discussion, inbox entries,
//! notifications and memories (migration 0024). Those rows belong to other
//! crates (comms, memory), so they are written here with plain SQL against
//! the shared schema, and the deletes are plain SQL too: the application
//! itself archives rather than hard-deletes tasks and employees.

mod common;

use aai_core::id::{ChannelId, EmployeeId, MessageId, TaskId};
use common::Fx;
use sqlx::SqlitePool;

const NOW: &str = "2026-01-01T00:00:00.000000Z";

async fn add_channel(
    pool: &SqlitePool,
    kind: &str,
    scope: Option<String>,
    direct_key: Option<String>,
) -> ChannelId {
    let id = ChannelId::new();
    sqlx::query(
        "INSERT INTO comms_channels (id, company_id, kind, scope_id, direct_key, name, created_by, created_at)
         VALUES (?, NULL, ?, ?, ?, 'c', 'system', ?)",
    )
    .bind(id.to_string())
    .bind(kind)
    .bind(scope)
    .bind(direct_key)
    .bind(NOW)
    .execute(pool)
    .await
    .unwrap();
    id
}

/// A message in `channel`, with an inbox entry for `recipient`.
async fn add_message(pool: &SqlitePool, channel: ChannelId, body: &str, recipient: &str) {
    let id = MessageId::new();
    sqlx::query(
        "INSERT INTO comms_messages (id, channel_id, author, kind, body, created_at) VALUES (?, ?, 'owner', 'chat', ?, ?)",
    )
    .bind(id.to_string())
    .bind(channel.to_string())
    .bind(body)
    .bind(NOW)
    .execute(pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO comms_inbox (recipient, reason, message_id, channel_id, created_at) VALUES (?, 'mention', ?, ?, ?)",
    )
    .bind(recipient)
    .bind(id.to_string())
    .bind(channel.to_string())
    .bind(NOW)
    .execute(pool)
    .await
    .unwrap();
}

async fn add_member(pool: &SqlitePool, channel: ChannelId, participant: &str) {
    sqlx::query("INSERT INTO comms_members (channel_id, participant, joined_at) VALUES (?, ?, ?)")
        .bind(channel.to_string())
        .bind(participant)
        .bind(NOW)
        .execute(pool)
        .await
        .unwrap();
}

async fn add_memory(pool: &SqlitePool, level: &str, scope: String, content: &str) {
    sqlx::query(
        "INSERT INTO memories (id, scope_level, scope_id, kind, title, content, importance, confidence, source, content_hash, created_at, updated_at)
         VALUES (?, ?, ?, 'fact', 'm', ?, 0.5, 0.5, '{}', ?, ?, ?)",
    )
    .bind(MessageId::new().to_string())
    .bind(level)
    .bind(scope)
    .bind(content)
    .bind(content)
    .bind(NOW)
    .bind(NOW)
    .execute(pool)
    .await
    .unwrap();
}

async fn add_notification(
    pool: &SqlitePool,
    id: &str,
    task: Option<TaskId>,
    employee: Option<EmployeeId>,
) {
    sqlx::query(
        "INSERT INTO notifications (id, kind, severity, title, task_id, employee_id, dedupe_key, created_at)
         VALUES (?, 'task_failed', 2, 'n', ?, ?, ?, ?)",
    )
    .bind(id)
    .bind(task.map(|t| t.to_string()))
    .bind(employee.map(|e| e.to_string()))
    .bind(id)
    .bind(NOW)
    .execute(pool)
    .await
    .unwrap();
}

async fn strings(pool: &SqlitePool, sql: &'static str) -> Vec<String> {
    sqlx::query_scalar(sql).fetch_all(pool).await.unwrap()
}

async fn count(pool: &SqlitePool, sql: &'static str) -> i64 {
    sqlx::query_scalar(sql).fetch_one(pool).await.unwrap()
}

fn emp_key(e: EmployeeId) -> String {
    format!("employee:{e}")
}

fn sorted(mut v: Vec<String>) -> Vec<String> {
    v.sort();
    v
}

#[tokio::test]
async fn deleting_a_task_erases_its_discussion_notifications_and_memories_only() {
    let fx = Fx::new().await;
    let pool = fx.db.pool().clone();
    let doomed = fx.task("doomed").await;
    let mut sub = fx.new_task("subtask");
    sub.parent = Some(doomed.id);
    let sub = fx.svc.create_task(sub).await.unwrap();
    let kept = fx.task("kept").await;

    let doomed_disc = add_channel(&pool, "task", Some(doomed.id.to_string()), None).await;
    add_message(&pool, doomed_disc, "doomed talk", "owner").await;
    let sub_disc = add_channel(&pool, "task", Some(sub.id.to_string()), None).await;
    add_message(&pool, sub_disc, "subtask talk", "owner").await;
    let kept_disc = add_channel(&pool, "task", Some(kept.id.to_string()), None).await;
    add_message(&pool, kept_disc, "kept talk", "owner").await;
    // A project channel whose scope id happens to equal the task id: only
    // task discussions are matched.
    let other_kind = add_channel(&pool, "project", Some(doomed.id.to_string()), None).await;

    add_notification(&pool, "n-doomed", Some(doomed.id), None).await;
    add_notification(&pool, "n-sub", Some(sub.id), None).await;
    add_notification(&pool, "n-kept", Some(kept.id), None).await;
    add_memory(&pool, "task", doomed.id.to_string(), "doomed fact").await;
    add_memory(&pool, "task", sub.id.to_string(), "subtask fact").await;
    add_memory(&pool, "task", kept.id.to_string(), "kept fact").await;
    // Another scope level that shares the id is not the task's memory.
    add_memory(&pool, "project", doomed.id.to_string(), "project fact").await;

    sqlx::query("DELETE FROM tasks WHERE id = ?")
        .bind(doomed.id.to_string())
        .execute(&pool)
        .await
        .unwrap();

    // The subtask went with its parent (foreign-key cascade), and the
    // trigger fired for it as well.
    assert_eq!(
        strings(&pool, "SELECT title FROM tasks").await,
        vec!["kept".to_string()]
    );
    assert_eq!(
        strings(&pool, "SELECT id FROM comms_channels ORDER BY id").await,
        sorted(vec![kept_disc.to_string(), other_kind.to_string()])
    );
    assert_eq!(
        strings(&pool, "SELECT body FROM comms_messages").await,
        vec!["kept talk".to_string()]
    );
    assert_eq!(count(&pool, "SELECT COUNT(*) FROM comms_inbox").await, 1);
    assert_eq!(
        count(
            &pool,
            "SELECT COUNT(*) FROM comms_messages_fts WHERE comms_messages_fts MATCH 'doomed OR subtask'"
        )
        .await,
        0,
        "the message index forgets the text too"
    );
    assert_eq!(
        strings(&pool, "SELECT id FROM notifications").await,
        vec!["n-kept".to_string()]
    );
    assert_eq!(
        strings(&pool, "SELECT content FROM memories ORDER BY content").await,
        vec!["kept fact".to_string(), "project fact".to_string()]
    );
    assert_eq!(
        count(
            &pool,
            "SELECT COUNT(*) FROM memories_fts WHERE memories_fts MATCH 'doomed OR subtask'"
        )
        .await,
        0
    );
}

#[tokio::test]
async fn deleting_an_employee_erases_their_conversations_and_memories_only() {
    let fx = Fx::new().await;
    let pool = fx.db.pool().clone();
    let ada = fx.add_employee("Ada").await;
    let bob = fx.add_employee("Bob").await;
    let t = fx.task("t").await;
    fx.start(t.id, ada).await;

    // Ada's direct conversations, in both key positions.
    let ada_owner = add_channel(
        &pool,
        "direct",
        None,
        Some(format!("{}|owner", emp_key(ada))),
    )
    .await;
    add_message(&pool, ada_owner, "ada private", &emp_key(ada)).await;
    let pair = sorted(vec![emp_key(ada), emp_key(bob)]);
    let ada_bob = add_channel(&pool, "direct", None, Some(pair.join("|"))).await;
    add_message(&pool, ada_bob, "ada and bob", &emp_key(bob)).await;
    let bob_owner = add_channel(
        &pool,
        "direct",
        None,
        Some(format!("{}|owner", emp_key(bob))),
    )
    .await;
    add_message(&pool, bob_owner, "bob private", &emp_key(bob)).await;
    // A shared channel survives; Ada's membership, read state and inbox
    // entries in it do not.
    let team = add_channel(&pool, "team", None, None).await;
    add_member(&pool, team, &emp_key(ada)).await;
    add_member(&pool, team, &emp_key(bob)).await;
    add_message(&pool, team, "team note for ada", &emp_key(ada)).await;
    sqlx::query(
        "INSERT INTO comms_read_state (channel_id, participant, last_read_seq, last_read_message_id, updated_at)
         VALUES (?, ?, 1, 'm', ?), (?, ?, 1, 'm', ?)",
    )
    .bind(team.to_string())
    .bind(emp_key(ada))
    .bind(NOW)
    .bind(team.to_string())
    .bind(emp_key(bob))
    .bind(NOW)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO comms_presence (employee_id, status, updated_at) VALUES (?, 'online', ?), (?, 'online', ?)",
    )
    .bind(ada.to_string())
    .bind(NOW)
    .bind(bob.to_string())
    .bind(NOW)
    .execute(&pool)
    .await
    .unwrap();
    add_notification(&pool, "n-ada", None, Some(ada)).await;
    add_notification(&pool, "n-bob", None, Some(bob)).await;
    add_memory(&pool, "employee", ada.to_string(), "ada fact").await;
    add_memory(&pool, "employee", bob.to_string(), "bob fact").await;
    add_memory(&pool, "task", t.id.to_string(), "task fact").await;

    sqlx::query("DELETE FROM employees WHERE id = ?")
        .bind(ada.to_string())
        .execute(&pool)
        .await
        .unwrap();

    assert_eq!(
        strings(&pool, "SELECT id FROM comms_channels ORDER BY id").await,
        sorted(vec![bob_owner.to_string(), team.to_string()])
    );
    assert_eq!(
        strings(&pool, "SELECT body FROM comms_messages ORDER BY body").await,
        vec!["bob private".to_string(), "team note for ada".to_string()]
    );
    assert_eq!(
        strings(&pool, "SELECT recipient FROM comms_inbox").await,
        vec![emp_key(bob)]
    );
    assert_eq!(
        strings(&pool, "SELECT participant FROM comms_members").await,
        vec![emp_key(bob)]
    );
    assert_eq!(
        strings(&pool, "SELECT participant FROM comms_read_state").await,
        vec![emp_key(bob)]
    );
    assert_eq!(
        strings(&pool, "SELECT employee_id FROM comms_presence").await,
        vec![bob.to_string()]
    );
    assert_eq!(
        strings(&pool, "SELECT id FROM notifications").await,
        vec!["n-bob".to_string()]
    );
    assert_eq!(
        strings(&pool, "SELECT content FROM memories ORDER BY content").await,
        vec!["bob fact".to_string(), "task fact".to_string()]
    );
    // The task itself stays; it merely loses its assignee (0001 foreign key).
    assert_eq!(fx.svc.get_task(t.id).await.unwrap().assignee, None);
}
