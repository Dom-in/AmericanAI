//! Seeding helpers: rows written with the column layout of the real
//! migrations, into a fresh in-memory database.
#![allow(dead_code)]

use aai_checkup::{CheckContext, CheckupConfig, Finding, Report, run_checkup};
use aai_storage::{Db, ts};
use chrono::{DateTime, Duration, TimeZone, Utc};
use serde_json::{Value, json};
use std::path::PathBuf;

pub fn now() -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 12, 18, 12, 0, 0).unwrap()
}

/// `now() - d`, stored format.
pub fn ago(d: Duration) -> String {
    ts(now() - d)
}

pub async fn db() -> Db {
    Db::open_in_memory().await.unwrap()
}

pub fn context() -> CheckContext {
    CheckContext {
        now: now(),
        home_dir: Some(PathBuf::from("C:\\Users\\owner")),
    }
}

pub async fn check(db: &Db) -> Report {
    run_checkup(db, &CheckupConfig::default(), &context()).await
}

pub fn ids(report: &Report) -> Vec<&str> {
    report.findings.iter().map(|f| f.id.as_str()).collect()
}

pub fn only<'a>(report: &'a Report, id: &'a str) -> Vec<&'a Finding> {
    report.with_id(id).collect()
}

pub async fn exec(db: &Db, sql: &'static str, binds: &[Value]) {
    let mut q = sqlx::query(sql);
    for b in binds {
        q = match b {
            Value::Null => q.bind(None::<String>),
            Value::Bool(v) => q.bind(*v),
            Value::Number(n) if n.is_i64() => q.bind(n.as_i64().unwrap()),
            Value::Number(n) => q.bind(n.as_f64().unwrap()),
            Value::String(s) => q.bind(s.clone()),
            other => q.bind(other.to_string()),
        };
    }
    q.execute(db.pool()).await.unwrap();
}

/// Lock on, and one completed backup an hour ago: the baseline that makes
/// an otherwise empty database produce no findings.
pub async fn healthy_baseline(db: &Db) {
    exec(
        db,
        "INSERT INTO security_state (id, auth_mode, updated_at) VALUES (1, 'locked', ?)",
        &[json!(ago(Duration::days(1)))],
    )
    .await;
    backup(db, "b-ok", "completed", Duration::hours(1)).await;
}

pub async fn backup(db: &Db, id: &str, status: &str, finished_ago: Duration) {
    exec(
        db,
        "INSERT INTO backup_history (id, kind, status, started_at, finished_at) VALUES (?, 'manual', ?, ?, ?)",
        &[
            json!(id),
            json!(status),
            json!(ago(finished_ago + Duration::minutes(2))),
            json!(ago(finished_ago)),
        ],
    )
    .await;
}

pub async fn company(db: &Db, id: &str, name: &str, policy: Value, budget: Option<f64>) {
    exec(
        db,
        "INSERT INTO companies (id, name, monthly_budget_usd, policy, created_at, updated_at) VALUES (?, ?, ?, ?, ?, ?)",
        &[
            json!(id),
            json!(name),
            budget.map_or(Value::Null, |b| json!(b)),
            json!(policy.to_string()),
            json!(ago(Duration::days(90))),
            json!(ago(Duration::days(90))),
        ],
    )
    .await;
}

pub async fn employee(db: &Db, id: &str, company: &str, name: &str, profile: Value, status: &str) {
    exec(
        db,
        "INSERT INTO employees (id, company_id, name, title, role_kind, profile, status, created_at) VALUES (?, ?, ?, 'Engineer', 'specialist', ?, ?, ?)",
        &[
            json!(id),
            json!(company),
            json!(name),
            json!(profile.to_string()),
            json!(status),
            json!(ago(Duration::days(30))),
        ],
    )
    .await;
}

pub async fn task(db: &Db, id: &str, company: &str, title: &str) {
    exec(
        db,
        "INSERT INTO tasks (id, company_id, title, priority, status, created_at, updated_at) VALUES (?, ?, ?, 'normal', 'in_progress', ?, ?)",
        &[
            json!(id),
            json!(company),
            json!(title),
            json!(ago(Duration::days(2))),
            json!(ago(Duration::days(2))),
        ],
    )
    .await;
}

/// One model call. `cost` None: price unknown.
pub async fn usage(
    db: &Db,
    id: &str,
    when: Duration,
    employee: Option<&str>,
    task: Option<&str>,
    cost: Option<f64>,
    error_kind: Option<&str>,
) {
    exec(
        db,
        "INSERT INTO model_usage (id, at, account_id, model_id, employee_id, task_id, cost_usd, latency_ms, success, error_kind) VALUES (?, ?, 'acct-1', 'model-x', ?, ?, ?, 100, ?, ?)",
        &[
            json!(id),
            json!(ago(when)),
            employee.map_or(Value::Null, |e| json!(e)),
            task.map_or(Value::Null, |t| json!(t)),
            cost.map_or(Value::Null, |c| json!(c)),
            json!(error_kind.is_none()),
            error_kind.map_or(Value::Null, |k| json!(k)),
        ],
    )
    .await;
}

pub async fn run(db: &Db, id: &str, status: &str, updated_ago: Duration, reason: Option<&str>) {
    let state = json!({ "status_reason": reason, "steps": 3 });
    let finished = if status == "completed" || status == "failed" {
        json!(ago(updated_ago))
    } else {
        Value::Null
    };
    exec(
        db,
        "INSERT INTO agent_runs (id, employee_id, status, objective, state, created_at, updated_at, finished_at) VALUES (?, 'emp-1', ?, 'Write the release notes', ?, ?, ?, ?)",
        &[
            json!(id),
            json!(status),
            json!(state.to_string()),
            json!(ago(updated_ago + Duration::hours(1))),
            json!(ago(updated_ago)),
            finished,
        ],
    )
    .await;
}
