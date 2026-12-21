//! Integration tests of the memory service against an in-memory database.

mod context;
mod dedupe;
mod knowledge;
mod lessons;
mod lifecycle;
mod listing;
mod maintenance;
mod search;
mod secrets;
mod semantic;
mod transfer;

use aai_core::id::{CompanyId, EmployeeId, ProjectId, TaskId};
use aai_memory::{Kind, Memory, MemoryService, NewMemory, RememberOutcome, Scope, Source};
use aai_storage::Db;

pub async fn service() -> (Db, MemoryService) {
    let db = Db::open_in_memory().await.expect("in-memory database");
    let svc = MemoryService::new(&db);
    (db, svc)
}

pub fn note(scope: Scope, kind: Kind, content: &str) -> NewMemory {
    NewMemory::new(scope, kind, content, Source::user("test"))
}

/// Store and insist that a new memory was created.
pub async fn create(svc: &MemoryService, new: NewMemory) -> Memory {
    match svc.remember(new).await.expect("remember") {
        RememberOutcome::Created { memory } => memory,
        other => panic!("expected a new memory, got {other:?}"),
    }
}

pub fn employee() -> Scope {
    Scope::Employee(EmployeeId::new())
}

pub fn project() -> Scope {
    Scope::Project(ProjectId::new())
}

pub fn company() -> Scope {
    Scope::Company(CompanyId::new())
}

pub fn task() -> Scope {
    Scope::Task(TaskId::new())
}

pub async fn count(db: &Db, sql: &'static str) -> i64 {
    sqlx::query_scalar(sql)
        .fetch_one(db.pool())
        .await
        .expect("count query")
}

pub async fn fts_matches(db: &Db, word: &str) -> i64 {
    sqlx::query_scalar("SELECT COUNT(*) FROM memories_fts WHERE memories_fts MATCH ?")
        .bind(format!("\"{word}\""))
        .fetch_one(db.pool())
        .await
        .expect("fts query")
}
