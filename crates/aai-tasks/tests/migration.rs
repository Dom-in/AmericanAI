//! The task-extension migration must be purely additive and must apply on
//! top of a database that already holds tasks.

use aai_core::id::{CompanyId, TaskId};
use aai_tasks::repo::{TaskFilter, TaskRepo};
use aai_tasks::{TaskCategory, TaskStatus};
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
use std::str::FromStr;

const FOUNDATION: &str = include_str!("../../aai-storage/migrations/0001_foundation.sql");
const TASKS: &str = include_str!("../../aai-storage/migrations/0003_tasks.sql");
const EXTENSION: &str = include_str!("../../aai-storage/migrations/0015_tasks_ext.sql");

/// The migration with comments removed, split into statements.
fn statements(sql: &str) -> Vec<String> {
    sql.lines()
        .map(|l| l.split("--").next().unwrap_or_default())
        .collect::<Vec<_>>()
        .join("\n")
        .split(';')
        .map(|s| s.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|s| !s.is_empty())
        .collect()
}

#[test]
fn the_migration_only_adds() {
    for statement in statements(EXTENSION) {
        let upper = statement.to_uppercase();
        let additive = upper.starts_with("CREATE TABLE ")
            || upper.starts_with("CREATE INDEX ")
            || (upper.starts_with("ALTER TABLE TASKS ADD COLUMN "))
            // The one data statement: initial manual order for existing rows.
            || upper.starts_with("UPDATE TASKS SET RANK = ");
        assert!(additive, "not additive: {statement}");
        // Foreign-key clauses (`ON DELETE CASCADE`) are declarations, not deletes.
        let upper = upper.replace("ON DELETE ", "");
        for forbidden in ["DROP ", "DELETE ", "RENAME ", "REPLACE "] {
            assert!(!upper.contains(forbidden), "{forbidden}in: {statement}");
        }
    }
}

#[tokio::test]
async fn it_applies_on_top_of_a_database_that_already_has_tasks() {
    let opts = SqliteConnectOptions::from_str("sqlite::memory:")
        .unwrap()
        .foreign_keys(true);
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .idle_timeout(None)
        .max_lifetime(None)
        .connect_with(opts)
        .await
        .unwrap();
    sqlx::raw_sql(FOUNDATION).execute(&pool).await.unwrap();
    sqlx::raw_sql(TASKS).execute(&pool).await.unwrap();

    // A database from before the extension: two companies, tasks in various
    // states, a dependency, and events (one of them with a broken payload).
    let (acme, other) = (CompanyId::new(), CompanyId::new());
    for c in [acme, other] {
        sqlx::query("INSERT INTO companies (id, name, created_at, updated_at) VALUES (?, 'c', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')")
            .bind(c.to_string())
            .execute(&pool)
            .await
            .unwrap();
    }
    let mut ids = Vec::new();
    for (i, (company, status)) in [
        (acme, "backlog"),
        (other, "ready"),
        (acme, "in_progress"),
        (acme, "completed"),
    ]
    .into_iter()
    .enumerate()
    {
        let id = TaskId::new();
        sqlx::query(
            "INSERT INTO tasks (id, company_id, title, priority, status, created_at, updated_at)
             VALUES (?, ?, ?, 'normal', ?, ?, ?)",
        )
        .bind(id.to_string())
        .bind(company.to_string())
        .bind(format!("legacy {i}"))
        .bind(status)
        .bind(format!("2026-02-0{}T00:00:00.000000Z", i + 1))
        .bind(format!("2026-02-0{}T00:00:00.000000Z", i + 1))
        .execute(&pool)
        .await
        .unwrap();
        ids.push(id);
    }
    sqlx::query("INSERT INTO task_dependencies (task_id, depends_on_id) VALUES (?, ?)")
        .bind(ids[0].to_string())
        .bind(ids[2].to_string())
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO events (id, kind, at, summary, payload) VALUES
         ('e1', 'agent_started', '2026-02-01T00:00:00Z', 'ok', '{\"task_id\": \"x\"}'),
         ('e2', 'agent_started', '2026-02-01T00:00:00Z', 'broken', '{not json'),
         ('e3', 'settings_changed', '2026-02-01T00:00:00Z', 'null', 'null')",
    )
    .execute(&pool)
    .await
    .unwrap();

    sqlx::raw_sql(EXTENSION).execute(&pool).await.unwrap();

    // Existing tasks load through the extended mapping with honest defaults.
    let repo = TaskRepo::new(pool.clone());
    let tasks = repo.list(&TaskFilter::company(acme)).await.unwrap();
    assert_eq!(tasks.len(), 3);
    for t in &tasks {
        assert_eq!(t.category, TaskCategory::Other);
        assert_eq!(
            (
                t.milestone,
                t.started_at,
                t.status_changed_at,
                t.active_micros
            ),
            (None, None, None, 0),
            "no time is invented for work done before tracking existed"
        );
        assert!(t.pause.is_none() && t.phase.is_none() && t.progress_note.is_none());
    }
    // Their manual order starts as their creation order, per company.
    let ranks: Vec<i64> = tasks.iter().map(|t| t.rank).collect();
    assert_eq!(ranks, vec![1024, 2048, 3072]);
    let foreign = repo.list(&TaskFilter::company(other)).await.unwrap();
    assert_eq!(foreign[0].rank, 1024);
    assert_eq!(tasks[1].status, TaskStatus::InProgress);
    // The new filters work on old rows too.
    let blocked = repo
        .list(&TaskFilter::company(acme).with_blockers(true))
        .await
        .unwrap();
    assert_eq!(
        blocked.iter().map(|t| t.id).collect::<Vec<_>>(),
        vec![ids[0]]
    );

    // The events index was built despite the malformed payload.
    let (indexed,): (i64,) = sqlx::query_as(
        "SELECT COUNT(*) FROM sqlite_master WHERE type = 'index' AND name = 'idx_events_payload_task'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(indexed, 1);
    let plan: Vec<(i64, i64, i64, String)> = sqlx::query_as(
        "EXPLAIN QUERY PLAN SELECT kind FROM events
         WHERE (CASE WHEN json_valid(payload) THEN json_extract(payload, '$.task_id') END) = 'x'",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert!(
        plan.iter()
            .any(|row| row.3.contains("idx_events_payload_task")),
        "the timeline query uses the index: {plan:?}"
    );
}

#[test]
fn the_history_origin_migration_only_adds_a_column() {
    let statements = statements(include_str!(
        "../../aai-storage/migrations/0027_task_history_origin.sql"
    ));
    assert_eq!(
        statements,
        vec!["ALTER TABLE task_status_history ADD COLUMN origin TEXT".to_string()]
    );
}
