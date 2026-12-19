//! Migration 0032: the task full-text index keyed by integer, so the sync
//! triggers find a task's row by rowid instead of scanning the index.

use aai_storage::Db;
use aai_storage::sqlx::{self, Row, SqlitePool};
use std::time::Instant;

/// The index and triggers aai-tasks created on first use before 0032.
const OLD_SETUP: [&str; 5] = [
    "CREATE VIRTUAL TABLE task_search USING fts5(
        task_id UNINDEXED, company_id UNINDEXED, title, description,
        tokenize = 'unicode61 remove_diacritics 2')",
    "CREATE TRIGGER task_search_insert AFTER INSERT ON tasks BEGIN
        INSERT INTO task_search (task_id, company_id, title, description)
        VALUES (new.id, new.company_id, new.title, new.description);
     END",
    "CREATE TRIGGER task_search_update AFTER UPDATE OF title, description ON tasks
     WHEN old.title IS NOT new.title OR old.description IS NOT new.description BEGIN
        DELETE FROM task_search WHERE task_id = old.id;
        INSERT INTO task_search (task_id, company_id, title, description)
        VALUES (new.id, new.company_id, new.title, new.description);
     END",
    "CREATE TRIGGER task_search_delete AFTER DELETE ON tasks BEGIN
        DELETE FROM task_search WHERE task_id = old.id;
     END",
    "INSERT INTO task_search (task_id, company_id, title, description)
     SELECT id, company_id, title, description FROM tasks",
];

async fn seed(pool: &SqlitePool, tasks: i64) {
    sqlx::query(
        "INSERT INTO companies (id, name, created_at, updated_at)
         VALUES ('c1', 'One', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
    )
    .execute(pool)
    .await
    .unwrap();
    sqlx::query(
        "WITH RECURSIVE n(i) AS (SELECT 0 UNION ALL SELECT i + 1 FROM n WHERE i < ? - 1)
         INSERT INTO tasks (id, company_id, title, description, priority, status, created_at, updated_at)
         SELECT 't' || i, 'c1', 'Task ' || i || ' alpha', 'body ' || i, 'medium', 'draft',
                '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z' FROM n",
    )
    .bind(tasks)
    .execute(pool)
    .await
    .unwrap();
}

async fn hits(pool: &SqlitePool, expression: &str) -> Vec<String> {
    sqlx::query_scalar(
        "SELECT task_id FROM task_search WHERE task_search MATCH ? AND company_id = 'c1' ORDER BY task_id",
    )
    .bind(expression)
    .fetch_all(pool)
    .await
    .unwrap()
}

async fn index_rows(pool: &SqlitePool) -> i64 {
    sqlx::query_scalar("SELECT COUNT(*) FROM task_search")
        .fetch_one(pool)
        .await
        .unwrap()
}

#[tokio::test]
async fn triggers_keep_the_index_in_step_with_tasks() {
    let db = Db::open_in_memory().await.unwrap();
    let pool = db.pool();
    seed(pool, 3).await;
    assert_eq!(hits(pool, "alpha").await, ["t0", "t1", "t2"]);

    sqlx::query("UPDATE tasks SET title = 'Renamed beta' WHERE id = 't1'")
        .execute(pool)
        .await
        .unwrap();
    assert_eq!(hits(pool, "alpha").await, ["t0", "t2"]);
    assert_eq!(hits(pool, "beta").await, ["t1"]);
    // Changing another column leaves the index alone.
    sqlx::query("UPDATE tasks SET status = 'ready' WHERE id = 't1'")
        .execute(pool)
        .await
        .unwrap();
    assert_eq!(hits(pool, "beta").await, ["t1"]);

    sqlx::query("DELETE FROM tasks WHERE id = 't0'")
        .execute(pool)
        .await
        .unwrap();
    assert_eq!(hits(pool, "alpha").await, ["t2"]);
    assert_eq!(index_rows(pool).await, 2);
    let keys: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM task_search_keys")
        .fetch_one(pool)
        .await
        .unwrap();
    assert_eq!(keys, 2);

    // A new task with a reused id gets a fresh key and row.
    sqlx::query(
        "INSERT INTO tasks (id, company_id, title, description, priority, status, created_at, updated_at)
         VALUES ('t0', 'c1', 'Back gamma', '', 'medium', 'draft', '2026-01-02T00:00:00Z', '2026-01-02T00:00:00Z')",
    )
    .execute(pool)
    .await
    .unwrap();
    assert_eq!(hits(pool, "gamma").await, ["t0"]);
    // Every FTS row carries its key as rowid.
    let detached: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM task_search s LEFT JOIN task_search_keys k ON k.key = s.rowid
         WHERE k.task_id IS NOT s.task_id",
    )
    .fetch_one(pool)
    .await
    .unwrap();
    assert_eq!(detached, 0);
}

#[tokio::test]
async fn the_migration_rebuilds_an_existing_old_index() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("old.db");
    {
        let pool = SqlitePool::connect(&format!("sqlite://{}?mode=rwc", path.display()))
            .await
            .unwrap();
        sqlx::migrate!("./migrations")
            .run_to(31, &pool)
            .await
            .unwrap();
        seed(&pool, 4).await;
        for statement in OLD_SETUP {
            sqlx::query(statement).execute(&pool).await.unwrap();
        }
        // Drift the old index from the tasks so the rebuild is visible.
        sqlx::query("DELETE FROM task_search WHERE task_id = 't3'")
            .execute(&pool)
            .await
            .unwrap();
        pool.close().await;
    }
    let db = Db::open(&path).await.unwrap();
    let pool = db.pool();
    assert_eq!(hits(pool, "alpha").await, ["t0", "t1", "t2", "t3"]);
    let triggers: Vec<String> = sqlx::query_scalar(
        "SELECT sql FROM sqlite_master WHERE type = 'trigger' AND name LIKE 'task_search_%'",
    )
    .fetch_all(pool)
    .await
    .unwrap();
    assert_eq!(triggers.len(), 3);
    assert!(
        triggers
            .iter()
            .all(|t| !t.contains("DELETE FROM task_search WHERE task_id")),
        "{triggers:#?}"
    );
    sqlx::query("UPDATE tasks SET description = 'delta' WHERE id = 't2'")
        .execute(pool)
        .await
        .unwrap();
    assert_eq!(hits(pool, "delta").await, ["t2"]);
    db.close().await;
}

/// The statement the update and delete triggers run must look the row up by
/// rowid (an FTS5 full scan shows as `VIRTUAL TABLE INDEX 0:`).
#[tokio::test]
async fn trigger_lookups_are_by_rowid() {
    let db = Db::open_in_memory().await.unwrap();
    let plan: Vec<String> = sqlx::query(
        "EXPLAIN QUERY PLAN DELETE FROM task_search
         WHERE rowid = (SELECT key FROM task_search_keys WHERE task_id = ?)",
    )
    .bind("t1")
    .fetch_all(db.pool())
    .await
    .unwrap()
    .iter()
    .map(|r| r.get::<String, _>("detail"))
    .collect();
    let joined = plan.join("\n");
    assert!(
        joined.contains("task_search_keys USING") && joined.contains("task_id=?"),
        "{joined}"
    );
    let fts = plan
        .iter()
        .find(|l| l.contains("task_search VIRTUAL TABLE"))
        .unwrap_or_else(|| panic!("{joined}"));
    assert!(!fts.trim_end().ends_with("INDEX 0:"), "{joined}");
}

async fn time_edits(pool: &SqlitePool, edits: i64) -> f64 {
    let start = Instant::now();
    for i in 0..edits {
        sqlx::query("UPDATE tasks SET title = ? WHERE id = ?")
            .bind(format!("Edited {i}"))
            .bind(format!("t{}", i * 7))
            .execute(pool)
            .await
            .unwrap();
    }
    start.elapsed().as_secs_f64() * 1000.0 / edits as f64
}

/// Measurement, not a check: `cargo test -p aai-storage --test task_search
/// -- --ignored --nocapture` prints the cost of one title edit with the old
/// and the new triggers on 20 000 tasks.
#[tokio::test]
#[ignore]
async fn measure_edit_cost() {
    let dir = tempfile::tempdir().unwrap();
    let old_path = dir.path().join("old.db");
    let pool = SqlitePool::connect(&format!("sqlite://{}?mode=rwc", old_path.display()))
        .await
        .unwrap();
    sqlx::migrate!("./migrations")
        .run_to(31, &pool)
        .await
        .unwrap();
    seed(&pool, 20_000).await;
    for statement in OLD_SETUP {
        sqlx::query(statement).execute(&pool).await.unwrap();
    }
    let old = time_edits(&pool, 200).await;
    pool.close().await;

    let db = Db::open(&dir.path().join("new.db")).await.unwrap();
    seed(db.pool(), 20_000).await;
    let new = time_edits(db.pool(), 200).await;
    println!("title edit, 20k tasks: old triggers {old:.3} ms, keyed triggers {new:.3} ms");
}
