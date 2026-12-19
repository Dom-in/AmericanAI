//! The audit trail: chaining, tamper detection, append-only enforcement,
//! redaction before writing, queries, export, archive segments, the event
//! recorder and the emergency stop.

mod chain;
mod contention;
mod events;
mod export;
mod queries;
mod secrets;

use super::{Env, env};
use crate::actor::{Actor, ActorKind, ActorRef};
use crate::audit::events::{entry_for, recorded_risk};
use crate::audit::{
    AnchorStatus, AuditEntry, AuditOutcome, AuditQuery, BreakKind, GENESIS_HASH, RawRow,
    TAMPER_ACTION, verify_segment_export,
};
use crate::authz::{Action, Decision, Resource};
use crate::error::SecurityError;
use crate::keys::{AUDIT_ANCHOR_NAME, AUDIT_KEY_NAME, KeyError, KeyProvider};
use crate::roles::{CompanyScope, Role};
use crate::secret::Secret;
use crate::{SecurityService, SegmentId};
use aai_core::id::{CompanyId, EmployeeId, RunId, TaskId};
use aai_core::{Event, EventKind, RiskLevel};
use serde_json::json;
use sqlx::Row;
use std::sync::Arc;

async fn count(e: &Env, query: AuditQuery) -> usize {
    e.svc.audit().query(&query).await.unwrap().entries.len()
}

fn entry(n: usize) -> AuditEntry {
    AuditEntry::custom(
        ActorRef::system(),
        format!("test.action_{}", n % 3),
        "thing",
        AuditOutcome::Allowed,
    )
    .with_resource_id(format!("thing-{n}"))
    .with_reason(format!("entry number {n}"))
    .with_details(json!({ "n": n }))
}

async fn fill(e: &Env, n: usize) {
    for i in 1..=n {
        e.clock.advance_secs(1);
        e.svc.audit().record(entry(i)).await.unwrap();
    }
}

async fn raw_rows(e: &Env) -> Vec<RawRow> {
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "SELECT {} FROM security_audit ORDER BY seq",
        crate::audit::ROW_COLS_FOR_TESTS
    )))
    .fetch_all(e.db.pool())
    .await
    .unwrap()
    .iter()
    .map(|r| RawRow {
        seq: r.get("seq"),
        id: r.get("id"),
        at: r.get("at"),
        actor_kind: r.get("actor_kind"),
        actor_id: r.get("actor_id"),
        session_id: r.get("session_id"),
        action: r.get("action"),
        resource_kind: r.get("resource_kind"),
        resource_id: r.get("resource_id"),
        outcome: r.get("outcome"),
        risk: r.get("risk"),
        reason: r.get("reason"),
        company_id: r.get("company_id"),
        task_id: r.get("task_id"),
        run_id: r.get("run_id"),
        details: r.get("details"),
        prev_hash: r.get("prev_hash"),
        hash: r.get("hash"),
        key_id: r.get("key_id"),
        mac: r.get("mac"),
    })
    .collect()
}

/// Everything stored in the audit table, as one string.
async fn dump_audit(e: &Env) -> String {
    raw_rows(e)
        .await
        .iter()
        .map(|r| serde_json::to_string(r).unwrap())
        .collect::<Vec<_>>()
        .join("\n")
}

/// A key store that is down.
struct BrokenKeys;
impl KeyProvider for BrokenKeys {
    fn get(&self, _: &str) -> Result<Option<Secret<String>>, KeyError> {
        Err(KeyError("credential manager unavailable".into()))
    }
    fn set(&self, _: &str, _: &Secret<String>) -> Result<(), KeyError> {
        Err(KeyError("credential manager unavailable".into()))
    }
}

/// A file-backed database in WAL mode with the production pool (eight
/// connections): the in-memory test database has a single connection and
/// cannot show write contention.
async fn file_env() -> (tempfile::TempDir, aai_storage::Db, SecurityService) {
    let dir = tempfile::tempdir().unwrap();
    let db = aai_storage::Db::open(&dir.path().join("audit.db"))
        .await
        .unwrap();
    let svc = SecurityService::for_tests(
        db.clone(),
        aai_core::EventBus::new(256),
        Arc::new(crate::keys::MemoryKeyProvider::new()),
        Arc::new(crate::clock::ManualClock::new(super::t0())),
    );
    sqlx::query("CREATE TABLE contention (id INTEGER PRIMARY KEY, v TEXT NOT NULL)")
        .execute(db.pool())
        .await
        .unwrap();
    (dir, db, svc)
}

/// Other writers committing on other connections while entries are appended.
/// Each one reads before it writes, like the domain services do.
fn spawn_contention(db: &aai_storage::Db, n: usize) -> Vec<tokio::task::JoinHandle<()>> {
    (0..n)
        .map(|i| {
            let pool = db.pool().clone();
            tokio::spawn(async move {
                for j in 0..5 {
                    let _ = sqlx::query("INSERT INTO contention (v) VALUES (?)")
                        .bind(format!("{i}-{j}"))
                        .execute(&pool)
                        .await;
                    tokio::task::yield_now().await;
                }
            })
        })
        .collect()
}
