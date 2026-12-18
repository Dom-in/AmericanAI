//! Deleting a company erases its communication and memory rows too
//! (migration 0023). Those subsystems are other crates, so their rows are
//! written here with plain SQL against the shared schema.

mod common;

use aai_core::id::{ChannelId, CompanyId, EmployeeId, MessageId, TaskId};
use aai_org::{CompanyPolicy, RoleKind};
use common::Harness;
use sqlx::SqlitePool;

const NOW: &str = "2026-01-01T00:00:00.000000Z";

async fn add_task(pool: &SqlitePool, company: CompanyId) -> TaskId {
    let id = TaskId::new();
    sqlx::query(
        "INSERT INTO tasks (id, company_id, title, priority, status, created_at, updated_at)
         VALUES (?, ?, 't', 'normal', 'backlog', ?, ?)",
    )
    .bind(id.to_string())
    .bind(company.to_string())
    .bind(NOW)
    .bind(NOW)
    .execute(pool)
    .await
    .unwrap();
    id
}

async fn add_channel(
    pool: &SqlitePool,
    company: Option<CompanyId>,
    kind: &str,
    scope: Option<String>,
    direct_key: Option<String>,
) -> ChannelId {
    let id = ChannelId::new();
    sqlx::query(
        "INSERT INTO comms_channels (id, company_id, kind, scope_id, direct_key, name, created_by, created_at)
         VALUES (?, ?, ?, ?, ?, 'c', 'system', ?)",
    )
    .bind(id.to_string())
    .bind(company.map(|c| c.to_string()))
    .bind(kind)
    .bind(scope)
    .bind(direct_key)
    .bind(NOW)
    .execute(pool)
    .await
    .unwrap();
    id
}

async fn add_message(pool: &SqlitePool, channel: ChannelId, author: &str, body: &str) {
    let id = MessageId::new();
    sqlx::query(
        "INSERT INTO comms_messages (id, channel_id, author, kind, body, created_at) VALUES (?, ?, ?, 'chat', ?, ?)",
    )
    .bind(id.to_string())
    .bind(channel.to_string())
    .bind(author)
    .bind(body)
    .bind(NOW)
    .execute(pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO comms_inbox (recipient, reason, message_id, channel_id, created_at) VALUES ('owner', 'mention', ?, ?, ?)",
    )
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

async fn count(pool: &SqlitePool, sql: &'static str) -> i64 {
    sqlx::query_scalar(sql).fetch_one(pool).await.unwrap()
}

fn emp_key(e: EmployeeId) -> String {
    format!("employee:{e}")
}

#[tokio::test]
async fn deleting_a_company_erases_its_comms_and_memories_only() {
    let h = Harness::new().await;
    let pool = h.db.pool().clone();
    let a = h.company("A", CompanyPolicy::default()).await;
    let b = h.company("B", CompanyPolicy::default()).await;
    let dept = h.department(a.id, "Dev").await;
    let ada = h.hire(a.id, "Ada", RoleKind::Ceo, None, None).await;
    let bob = h.hire(b.id, "Bob", RoleKind::Ceo, None, None).await;
    let a_task = add_task(&pool, a.id).await;
    let b_task = add_task(&pool, b.id).await;

    // Company A: a team channel, a task discussion recorded without a
    // company, a direct conversation with the owner, a membership in a
    // company-less channel, presence, a notification and memories.
    let a_team = add_channel(&pool, Some(a.id), "team", None, None).await;
    add_message(&pool, a_team, &emp_key(ada.id), "alpha secret").await;
    let a_disc = add_channel(&pool, None, "task", Some(a_task.to_string()), None).await;
    add_message(&pool, a_disc, &emp_key(ada.id), "alpha task talk").await;
    let a_direct = add_channel(
        &pool,
        None,
        "direct",
        None,
        Some(format!("{}|owner", emp_key(ada.id))),
    )
    .await;
    add_message(&pool, a_direct, &emp_key(ada.id), "alpha private").await;
    let shared = add_channel(&pool, None, "team", None, None).await;
    add_member(&pool, shared, &emp_key(ada.id)).await;
    add_member(&pool, shared, &emp_key(bob.id)).await;
    add_member(&pool, shared, "owner").await;
    sqlx::query("INSERT INTO comms_presence (employee_id, status, updated_at) VALUES (?, 'online', ?), (?, 'online', ?)")
        .bind(ada.id.to_string()).bind(NOW).bind(bob.id.to_string()).bind(NOW)
        .execute(&pool).await.unwrap();
    sqlx::query(
        "INSERT INTO notifications (id, kind, severity, title, company_id, task_id, dedupe_key, created_at)
         VALUES ('n1', 'task_failed', 2, 'A failed', ?, NULL, 'k1', ?),
                ('n2', 'task_failed', 2, 'A task', NULL, ?, 'k2', ?),
                ('n3', 'task_failed', 2, 'B failed', ?, NULL, 'k3', ?)",
    )
    .bind(a.id.to_string()).bind(NOW)
    .bind(a_task.to_string()).bind(NOW)
    .bind(b.id.to_string()).bind(NOW)
    .execute(&pool).await.unwrap();
    add_memory(&pool, "company", a.id.to_string(), "alpha company fact").await;
    add_memory(&pool, "shared", a.id.to_string(), "alpha shared fact").await;
    add_memory(&pool, "employee", ada.id.to_string(), "alpha employee fact").await;
    add_memory(&pool, "department", dept.id.to_string(), "alpha dept fact").await;
    add_memory(&pool, "task", a_task.to_string(), "alpha task fact").await;

    // Company B: must survive untouched.
    let b_team = add_channel(&pool, Some(b.id), "team", None, None).await;
    add_message(&pool, b_team, &emp_key(bob.id), "bravo note").await;
    let b_disc = add_channel(&pool, None, "task", Some(b_task.to_string()), None).await;
    add_message(&pool, b_disc, &emp_key(bob.id), "bravo task talk").await;
    add_memory(&pool, "company", b.id.to_string(), "bravo company fact").await;
    add_memory(&pool, "employee", bob.id.to_string(), "bravo employee fact").await;

    h.org.delete_company(a.id).await.unwrap();

    let channels: Vec<String> = sqlx::query_scalar("SELECT id FROM comms_channels ORDER BY id")
        .fetch_all(&pool)
        .await
        .unwrap();
    let mut expected = vec![shared.to_string(), b_team.to_string(), b_disc.to_string()];
    expected.sort();
    assert_eq!(channels, expected);
    assert_eq!(
        count(
            &pool,
            "SELECT COUNT(*) FROM comms_messages WHERE body LIKE 'alpha%'"
        )
        .await,
        0
    );
    assert_eq!(
        count(
            &pool,
            "SELECT COUNT(*) FROM comms_messages_fts WHERE comms_messages_fts MATCH 'alpha'"
        )
        .await,
        0,
        "the message index forgets the text too"
    );
    assert_eq!(count(&pool, "SELECT COUNT(*) FROM comms_messages").await, 2);
    assert_eq!(count(&pool, "SELECT COUNT(*) FROM comms_inbox").await, 2);
    let members: Vec<String> =
        sqlx::query_scalar("SELECT participant FROM comms_members ORDER BY participant")
            .fetch_all(&pool)
            .await
            .unwrap();
    let mut expected = vec![emp_key(bob.id), "owner".to_string()];
    expected.sort();
    assert_eq!(members, expected);
    assert_eq!(count(&pool, "SELECT COUNT(*) FROM comms_presence").await, 1);
    let notes: Vec<String> = sqlx::query_scalar("SELECT id FROM notifications ORDER BY id")
        .fetch_all(&pool)
        .await
        .unwrap();
    assert_eq!(notes, vec!["n3".to_string()]);
    let memories: Vec<String> = sqlx::query_scalar("SELECT content FROM memories ORDER BY content")
        .fetch_all(&pool)
        .await
        .unwrap();
    assert_eq!(memories, vec!["bravo company fact", "bravo employee fact"]);
    assert_eq!(
        count(
            &pool,
            "SELECT COUNT(*) FROM memories_fts WHERE memories_fts MATCH 'alpha'"
        )
        .await,
        0
    );
}

#[tokio::test]
async fn migration_0023_backfills_the_company_of_existing_task_discussions() {
    let h = Harness::new().await;
    let pool = h.db.pool().clone();
    let a = h.company("A", CompanyPolicy::default()).await;
    let task = add_task(&pool, a.id).await;
    let orphan = TaskId::new();
    // Recreate the pre-0023 state, then apply 0023 exactly as shipped.
    sqlx::query("DROP TRIGGER companies_cleanup_comms_memory")
        .execute(&pool)
        .await
        .unwrap();
    let legacy = add_channel(&pool, None, "task", Some(task.to_string()), None).await;
    let unknown = add_channel(&pool, None, "task", Some(orphan.to_string()), None).await;
    let team = add_channel(&pool, None, "team", None, None).await;
    sqlx::raw_sql(include_str!(
        "../../aai-storage/migrations/0023_company_cleanup.sql"
    ))
    .execute(&pool)
    .await
    .unwrap();
    let company_of = |id: ChannelId| {
        let pool = pool.clone();
        async move {
            sqlx::query_scalar::<_, Option<String>>(
                "SELECT company_id FROM comms_channels WHERE id = ?",
            )
            .bind(id.to_string())
            .fetch_one(&pool)
            .await
            .unwrap()
        }
    };
    assert_eq!(company_of(legacy).await, Some(a.id.to_string()));
    assert_eq!(company_of(unknown).await, None, "no task, nothing to infer");
    assert_eq!(
        company_of(team).await,
        None,
        "only task discussions are inferred"
    );
}
