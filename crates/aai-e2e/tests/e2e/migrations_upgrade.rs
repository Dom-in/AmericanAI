//! Upgrade from the committed schema. Migrations 0029 and 0032 are newer
//! files numbered below 0030 and 0031, which were already committed (see
//! docs/development/INTEGRATION_PLAN.md, section 6 "Migration number check").
//! A database built by the committed tree therefore has 0030 and 0031 but not
//! 0029 or 0032, and the current tree must apply those two out of order.
//!
//! The "committed" database is built from the migration files themselves (the
//! committed ones are unchanged in the working tree), plus the old task search
//! index that the committed aai-tasks created on first use, plus some data.
//! It is then opened with `Db::open`, which runs the full embedded set.

use aai_core::id::{CompanyId, TaskId};
use aai_storage::Db;
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
use std::path::{Path, PathBuf};
use std::str::FromStr;

/// Highest migration number in the committed tree.
const HIGHEST_COMMITTED: i64 = 31;
/// Migrations at or below `HIGHEST_COMMITTED` that were not committed.
const UNTRACKED_BELOW: [i64; 2] = [29, 32];

/// What the committed aai-tasks `SearchRepo::ensure_index` created on first use.
const OLD_TASK_SEARCH: [&str; 4] = [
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
];

fn migrations_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../aai-storage/migrations")
}

fn version_of(file: &Path) -> Option<i64> {
    let name = file.file_name()?.to_str()?;
    if !name.ends_with(".sql") {
        return None;
    }
    name.split('_').next()?.parse().ok()
}

/// Copy of the migrations a committed-tree database has applied.
fn committed_subset(into: &Path) -> Vec<i64> {
    let mut versions = vec![];
    for entry in std::fs::read_dir(migrations_dir()).unwrap() {
        let path = entry.unwrap().path();
        let Some(v) = version_of(&path) else { continue };
        if v <= HIGHEST_COMMITTED && !UNTRACKED_BELOW.contains(&v) {
            std::fs::copy(&path, into.join(path.file_name().unwrap())).unwrap();
            versions.push(v);
        }
    }
    versions.sort();
    versions
}

fn all_versions() -> Vec<i64> {
    let mut v: Vec<i64> = std::fs::read_dir(migrations_dir())
        .unwrap()
        .filter_map(|e| version_of(&e.unwrap().path()))
        .collect();
    v.sort();
    v
}

async fn table_exists(pool: &sqlx::SqlitePool, name: &str) -> bool {
    let row: Option<(String,)> =
        sqlx::query_as("SELECT name FROM sqlite_master WHERE type = 'table' AND name = ?")
            .bind(name)
            .fetch_optional(pool)
            .await
            .unwrap();
    row.is_some()
}

async fn search(pool: &sqlx::SqlitePool, word: &str) -> Vec<String> {
    sqlx::query_as::<_, (String,)>(
        "SELECT task_id FROM task_search WHERE task_search MATCH ? ORDER BY task_id",
    )
    .bind(word)
    .fetch_all(pool)
    .await
    .unwrap()
    .into_iter()
    .map(|(id,)| id)
    .collect()
}

#[tokio::test]
async fn a_database_from_the_committed_tree_upgrades_cleanly_out_of_order() {
    let dir = tempfile::tempdir().unwrap();
    let subset_dir = dir.path().join("committed-migrations");
    std::fs::create_dir_all(&subset_dir).unwrap();
    let committed = committed_subset(&subset_dir);
    assert!(committed.contains(&30) && committed.contains(&31));
    assert!(!committed.contains(&29) && !committed.contains(&32));
    let db_path = dir.path().join("americanai.db");

    // 1. The committed tree's database, with data and the old search index.
    let company = CompanyId::new().to_string();
    let (old_task, other_task) = (TaskId::new().to_string(), TaskId::new().to_string());
    {
        let opts = SqliteConnectOptions::from_str(&format!("sqlite://{}", db_path.display()))
            .unwrap()
            .create_if_missing(true)
            .foreign_keys(true);
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(opts)
            .await
            .unwrap();
        let migrator = sqlx::migrate::Migrator::new(subset_dir.as_path())
            .await
            .unwrap();
        migrator.run(&pool).await.unwrap();
        for statement in OLD_TASK_SEARCH {
            sqlx::query(statement).execute(&pool).await.unwrap();
        }
        let now = "2026-01-01T00:00:00Z";
        sqlx::query(
            "INSERT INTO companies (id, name, created_at, updated_at) VALUES (?, 'Studio', ?, ?)",
        )
        .bind(&company)
        .bind(now)
        .bind(now)
        .execute(&pool)
        .await
        .unwrap();
        for (id, title) in [
            (&old_task, "Zephyr release notes"),
            (&other_task, "Quarterly report"),
        ] {
            sqlx::query(
                "INSERT INTO tasks (id, company_id, title, priority, status, created_at, updated_at)
                 VALUES (?, ?, ?, 'normal', 'ready', ?, ?)",
            )
            .bind(id)
            .bind(&company)
            .bind(title)
            .bind(now)
            .bind(now)
            .execute(&pool)
            .await
            .unwrap();
        }
        assert_eq!(search(&pool, "zephyr").await, vec![old_task.clone()]);
        assert!(!table_exists(&pool, "bridge_offloads").await);
        assert!(!table_exists(&pool, "task_search_keys").await);
        pool.close().await;
    }

    // 2. Open it with the current tree: every missing migration is applied,
    //    including 0029 and 0032 after 0030 and 0031.
    let db = Db::open(&db_path)
        .await
        .unwrap_or_else(|e| panic!("upgrading a committed-tree database failed: {e}"));
    let pool = db.pool();
    let applied: Vec<(i64, bool)> =
        sqlx::query_as("SELECT version, success FROM _sqlx_migrations ORDER BY version")
            .fetch_all(pool)
            .await
            .unwrap();
    assert!(applied.iter().all(|(_, ok)| *ok), "{applied:?}");
    assert_eq!(
        applied.iter().map(|(v, _)| *v).collect::<Vec<_>>(),
        all_versions(),
        "every migration is recorded once"
    );
    // 0029 and 0032 were installed after 0031.
    let order: Vec<(i64,)> =
        sqlx::query_as("SELECT version FROM _sqlx_migrations ORDER BY installed_on, rowid")
            .fetch_all(pool)
            .await
            .unwrap();
    let pos = |v: i64| order.iter().position(|(x,)| *x == v).unwrap();
    assert!(pos(29) > pos(31) && pos(32) > pos(31), "{order:?}");

    // The tables exist, and the data survived.
    for table in [
        "bridge_offloads",
        "task_search_keys",
        "task_search",
        "assistant_conversations",
        "tasks",
    ] {
        assert!(table_exists(pool, table).await, "{table} is missing");
    }
    let tasks: (i64,) = sqlx::query_as("SELECT count(*) FROM tasks")
        .fetch_one(pool)
        .await
        .unwrap();
    assert_eq!(tasks.0, 2);

    // 0032 rebuilt the search index from the old tasks, and its triggers work.
    assert_eq!(search(pool, "zephyr").await, vec![old_task.clone()]);
    let keys: (i64,) = sqlx::query_as("SELECT count(*) FROM task_search_keys")
        .fetch_one(pool)
        .await
        .unwrap();
    assert_eq!(keys.0, 2);
    sqlx::query("UPDATE tasks SET title = 'Zephyr budget' WHERE id = ?")
        .bind(&other_task)
        .execute(pool)
        .await
        .unwrap();
    let mut both = vec![old_task.clone(), other_task.clone()];
    both.sort();
    assert_eq!(search(pool, "zephyr").await, both);
    sqlx::query("DELETE FROM tasks WHERE id = ?")
        .bind(&old_task)
        .execute(pool)
        .await
        .unwrap();
    assert_eq!(search(pool, "zephyr").await, vec![other_task.clone()]);
    db.close().await;

    // 3. Re-opening the upgraded database is a no-op.
    let again = Db::open(&db_path).await.unwrap();
    again.close().await;
}
