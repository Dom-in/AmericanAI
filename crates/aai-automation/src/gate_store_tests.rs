//! Unit tests of the gate store against a real in-memory database.

use super::*;
use aai_storage::Db;
use serde_json::json;

const WORKFLOW: &str = "INSERT INTO automation_workflows (id, name, trigger_kind, version, definition, created_at, updated_at) VALUES (?, 'w', 'manual', 1, '{}', 'x', 'x')";
const RUN: &str = "INSERT INTO automation_runs (id, workflow_id, workflow_version, trigger_kind, trigger, status, created_at) VALUES (?, ?, 1, 'event', '{}', 'running', 'x')";

fn at(s: &str) -> DateTime<Utc> {
    parse_ts(s).unwrap()
}

async fn fixture() -> (Db, GateStore, WorkflowId) {
    let db = Db::open_in_memory().await.unwrap();
    let wf = WorkflowId::new();
    sqlx::query(WORKFLOW)
        .bind(wf.to_string())
        .execute(db.pool())
        .await
        .unwrap();
    let store = GateStore::new(db.pool().clone());
    (db, store, wf)
}

async fn run(db: &Db, wf: WorkflowId) -> WorkflowRunId {
    let id = WorkflowRunId::new();
    sqlx::query(RUN)
        .bind(id.to_string())
        .bind(wf.to_string())
        .execute(db.pool())
        .await
        .unwrap();
    id
}

#[tokio::test]
async fn an_older_check_cannot_move_the_cursor_back() {
    let (_db, store, wf) = fixture().await;
    let t = at("2026-12-18T10:00:00Z");
    store
        .commit_cursor(wf, &json!("c2"), t + Duration::minutes(5), t)
        .await
        .unwrap();
    store.commit_cursor(wf, &json!("c1"), t, t).await.unwrap();
    assert_eq!(
        store.check_state(wf).await.unwrap().cursor,
        Some(json!("c2"))
    );
    store
        .commit_cursor(wf, &json!("c3"), t + Duration::minutes(9), t)
        .await
        .unwrap();
    assert_eq!(
        store.check_state(wf).await.unwrap().cursor,
        Some(json!("c3"))
    );
}

#[tokio::test]
async fn failures_back_off_and_a_good_check_clears_it() {
    let (_db, store, wf) = fixture().await;
    let t = at("2026-12-18T10:00:00Z");
    let backoff = |n: u32| Duration::minutes(15 * i64::from(n));
    assert_eq!(
        store.check_failed(wf, "x", t, backoff).await.unwrap(),
        (1, t + Duration::minutes(15))
    );
    assert_eq!(
        store.check_failed(wf, "x", t, backoff).await.unwrap(),
        (2, t + Duration::minutes(30))
    );
    store
        .check_ok(wf, CheckOutcome::NothingNew, t)
        .await
        .unwrap();
    let health = store.check_state(wf).await.unwrap().health.unwrap();
    assert_eq!(health.consecutive_failures, 0);
    assert_eq!(health.backoff_until, None);
    assert_eq!(health.last_error, None);
    assert_eq!(health.last_outcome, Some(CheckOutcome::NothingNew));
}

#[tokio::test]
async fn a_claim_counts_once_and_caps_only_when_enforced() {
    let (db, store, wf) = fixture().await;
    let t = at("2026-12-18T10:00:00Z");
    let limits = |enforce| ClaimLimits {
        automation: Some(1),
        company: None,
        since: at("2026-12-18T00:00:00Z"),
        enforce,
    };
    let a = run(&db, wf).await;
    assert_eq!(
        store
            .claim_model_run(a, ClaimFor::Run, wf, &limits(true), t)
            .await
            .unwrap(),
        ModelClaim::Granted
    );
    assert_eq!(
        store
            .claim_model_run(a, ClaimFor::Run, wf, &limits(true), t)
            .await
            .unwrap(),
        ModelClaim::AlreadyGranted,
        "a resumed run is not counted twice"
    );
    let b = run(&db, wf).await;
    assert_eq!(
        store
            .claim_model_run(b, ClaimFor::Run, wf, &limits(true), t)
            .await
            .unwrap(),
        ModelClaim::Denied {
            scope: CapScope::Automation,
            used: 1,
            limit: 1
        }
    );
    assert_eq!(
        store
            .claim_model_run(b, ClaimFor::Run, wf, &limits(false), t)
            .await
            .unwrap(),
        ModelClaim::Granted
    );
    assert_eq!(
        store
            .model_runs_of_workflow(wf, at("2026-12-18T00:00:00Z"))
            .await
            .unwrap(),
        2
    );
    assert_eq!(
        store
            .model_runs_of_workflow(wf, at("2026-12-19T00:00:00Z"))
            .await
            .unwrap(),
        0
    );
}
