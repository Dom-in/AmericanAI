//! Seeding helpers: plain inserts into the real schema of an in-memory
//! database, so the digest reads exactly what the owning crates write.
#![allow(dead_code, clippy::too_many_arguments)]

use aai_storage::Db;
use aai_storage::sqlx::{self, AssertSqlSafe};

pub async fn db() -> Db {
    let db = Db::open_in_memory().await.unwrap();
    exec(&db, "INSERT INTO companies (id, name, created_at, updated_at) VALUES ('c1', 'Acme', ?1, ?1), ('c2', 'Beta', ?1, ?1)", &[T0]).await;
    exec(
        &db,
        "INSERT INTO employees (id, company_id, name, title, role_kind, status, created_at) VALUES \
         ('e1', 'c1', 'Ada', 'Engineer', 'specialist', 'active', ?1), \
         ('e2', 'c2', 'Bo', 'Writer', 'specialist', 'active', ?1)",
        &[T0],
    )
    .await;
    db
}

pub const T0: &str = "2026-01-01T00:00:00.000000Z";

/// `2026-12-18T<hh:mm>:00.000000Z`.
pub fn at(hhmm: &str) -> String {
    format!("2026-12-18T{hhmm}:00.000000Z")
}

pub async fn exec(db: &Db, sql: &str, args: &[&str]) {
    let mut q = sqlx::query(AssertSqlSafe(sql.to_string()));
    for a in args {
        q = q.bind(a.to_string());
    }
    q.execute(db.pool())
        .await
        .unwrap_or_else(|e| panic!("seed failed: {e}\n{sql}"));
}

pub async fn task(
    db: &Db,
    id: &str,
    company: &str,
    assignee: Option<&str>,
    status: &str,
    changed: &str,
) {
    let mut q = sqlx::query(
        "INSERT INTO tasks (id, company_id, assignee_id, title, priority, status, created_at, updated_at, status_changed_at, completed_at) \
         VALUES (?, ?, ?, ?, 'medium', ?, ?, ?, ?, ?)",
    )
    .bind(id)
    .bind(company)
    .bind(assignee)
    .bind(format!("Task {id}"))
    .bind(status)
    .bind(T0)
    .bind(changed)
    .bind(changed);
    q = q.bind((status == "completed").then_some(changed));
    q.execute(db.pool()).await.unwrap();
}

pub async fn status_reason(db: &Db, task: &str, reason: &str) {
    sqlx::query("UPDATE tasks SET status_reason = ? WHERE id = ?")
        .bind(reason)
        .bind(task)
        .execute(db.pool())
        .await
        .unwrap();
}

pub async fn history(
    db: &Db,
    task: &str,
    company: &str,
    from: &str,
    to: &str,
    when: &str,
    actor: &str,
) {
    sqlx::query(
        "INSERT INTO task_status_history (task_id, company_id, from_status, to_status, at, actor, reason, cause) \
         VALUES (?, ?, ?, ?, ?, ?, ?, 'seed')",
    )
    .bind(task)
    .bind(company)
    .bind(from)
    .bind(to)
    .bind(when)
    .bind(actor)
    .bind(format!("{from} -> {to}"))
    .execute(db.pool())
    .await
    .unwrap();
}

pub const OWNER_ACTOR: &str = r#"{"kind":"owner"}"#;
pub const SYSTEM_ACTOR: &str = r#"{"kind":"system"}"#;

pub async fn approval(
    db: &Db,
    id: &str,
    risk: &str,
    company: &str,
    employee: &str,
    created: &str,
    status: &str,
) {
    sqlx::query(
        "INSERT INTO tool_approvals (id, tool, tool_version, arguments, args_digest, summary, risk, effect, run_id, \
         employee_id, company_id, workspace_root, status, created_at) \
         VALUES (?, 'fs.write', '1', '{}', 'd', ?, ?, 'write', 'run', ?, ?, '/w', ?, ?)",
    )
    .bind(id)
    .bind(format!("Write a file ({id})"))
    .bind(risk)
    .bind(employee)
    .bind(company)
    .bind(status)
    .bind(created)
    .execute(db.pool())
    .await
    .unwrap();
}

/// A question from `employee` to the owner, with the run it needs.
pub async fn question(db: &Db, id: &str, company: &str, employee: &str, asked: &str, status: &str) {
    let run_id = format!("run-{id}");
    run(
        db,
        &run_id,
        employee,
        company,
        None,
        "waiting_for_approval",
        asked,
        asked,
    )
    .await;
    let answered = (status != "open").then_some(asked);
    sqlx::query(
        "INSERT INTO employee_questions (id, company_id, employee_id, task_id, run_id, question, choices, \
         recommended, recommended_reason, asked_at, status, answer_choice, answered_by, answered_at) \
         VALUES (?, ?, ?, 't', ?, ?, '[]', 0, 'why', ?, ?, 0, 'user:u', ?)",
    )
    .bind(id)
    .bind(company)
    .bind(employee)
    .bind(run_id)
    .bind(format!("Question {id}?"))
    .bind(asked)
    .bind(status)
    .bind(answered)
    .execute(db.pool())
    .await
    .unwrap();
}

pub async fn plan(db: &Db, id: &str, company: &str, status: &str, updated: &str) {
    sqlx::query(
        "INSERT INTO planner_sessions (id, company_id, objective, status, request, created_at, updated_at) \
         VALUES (?, ?, ?, ?, '{}', ?, ?)",
    )
    .bind(id)
    .bind(company)
    .bind(format!("Objective {id}"))
    .bind(status)
    .bind(updated)
    .bind(updated)
    .execute(db.pool())
    .await
    .unwrap();
}

pub async fn proposal(db: &Db, id: &str, status: &str, created: &str) {
    exec(
        db,
        "INSERT OR IGNORE INTO assistant_conversations (id, title, created_at, updated_at) VALUES ('conv', 'Main', ?1, ?1)",
        &[T0],
    )
    .await;
    exec(
        db,
        "INSERT INTO assistant_proposals (id, conversation_id, actions, reason, status, created_at) \
         VALUES (?1, 'conv', '[]', 'split', ?2, ?3)",
        &[id, status, created],
    )
    .await;
}

/// A message from `author` in channel `ch-<company>` and an inbox row for
/// `recipient`.
pub async fn inbox(
    db: &Db,
    n: &str,
    company: &str,
    author: &str,
    recipient: &str,
    reason: &str,
    when: &str,
    handled: bool,
) {
    let ch = format!("ch-{company}");
    exec(
        db,
        "INSERT OR IGNORE INTO comms_channels (id, company_id, kind, name, created_by, created_at) VALUES (?1, ?2, 'team', ?3, 'owner', ?4)",
        &[&ch, company, &format!("team-{company}"), T0],
    )
    .await;
    let msg = format!("m{n}");
    exec(
        db,
        "INSERT INTO comms_messages (id, channel_id, author, kind, body, created_at) VALUES (?1, ?2, ?3, 'text', ?4, ?5)",
        &[&msg, &ch, author, &format!("Question {n}\nsecond line"), when],
    )
    .await;
    let handled_at = if handled { when } else { "" };
    exec(
        db,
        "INSERT INTO comms_inbox (recipient, reason, message_id, channel_id, created_at, handled_at) VALUES (?1, ?2, ?3, ?4, ?5, NULLIF(?6, ''))",
        &[recipient, reason, &msg, &ch, when, handled_at],
    )
    .await;
}

pub async fn run(
    db: &Db,
    id: &str,
    employee: &str,
    company: &str,
    task: Option<&str>,
    status: &str,
    created: &str,
    updated: &str,
) {
    let finished = matches!(status, "failed" | "completed").then_some(updated);
    sqlx::query(
        "INSERT INTO agent_runs (id, employee_id, company_id, task_id, status, objective, state, created_at, updated_at, finished_at) \
         VALUES (?, ?, ?, ?, ?, ?, '{\"status_reason\":\"model refused\"}', ?, ?, ?)",
    )
    .bind(id)
    .bind(employee)
    .bind(company)
    .bind(task)
    .bind(status)
    .bind(format!("Objective {id}"))
    .bind(created)
    .bind(updated)
    .bind(finished)
    .execute(db.pool())
    .await
    .unwrap();
}

pub async fn notification(
    db: &Db,
    id: &str,
    severity: i64,
    company: Option<&str>,
    task: Option<&str>,
    created: &str,
    read: bool,
    dismissed: bool,
) {
    sqlx::query(
        "INSERT INTO notifications (id, kind, severity, title, task_id, company_id, dedupe_key, created_at, read_at, dismissed_at) \
         VALUES (?, 'task_failed', ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(id)
    .bind(severity)
    .bind(format!("Notice {id}"))
    .bind(task)
    .bind(company)
    .bind(id)
    .bind(created)
    .bind(read.then_some(created))
    .bind(dismissed.then_some(created))
    .execute(db.pool())
    .await
    .unwrap();
}

pub async fn usage(
    db: &Db,
    id: &str,
    when: &str,
    employee: Option<&str>,
    cost: Option<f64>,
    success: bool,
) {
    sqlx::query(
        "INSERT INTO model_usage (id, at, account_id, model_id, employee_id, input_tokens, output_tokens, cost_usd, latency_ms, success) \
         VALUES (?, ?, 'acc', 'model', ?, 100, 20, ?, 5, ?)",
    )
    .bind(id)
    .bind(when)
    .bind(employee)
    .bind(cost)
    .bind(success)
    .execute(db.pool())
    .await
    .unwrap();
}

/// An automation run in `status` at its step `ask`.
pub async fn automation_run(
    db: &Db,
    id: &str,
    company: Option<&str>,
    status: &str,
    prompt: &str,
    asked: &str,
) {
    sqlx::query(
        "INSERT INTO automation_workflows (id, company_id, name, trigger_kind, version, definition, created_at, updated_at) \
         VALUES (?, ?, 'Weekly post', 'manual', 1, '{}', ?, ?)",
    )
    .bind(format!("w-{id}"))
    .bind(company)
    .bind(asked)
    .bind(asked)
    .execute(db.pool())
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO automation_runs (id, workflow_id, workflow_version, company_id, trigger_kind, trigger, status, current_step, created_at) \
         VALUES (?, ?, 1, ?, 'manual', '{}', ?, 'ask', ?)",
    )
    .bind(id)
    .bind(format!("w-{id}"))
    .bind(company)
    .bind(status)
    .bind(asked)
    .execute(db.pool())
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO automation_step_runs (run_id, step_id, seq, status, approval, started_at) \
         VALUES (?, 'ask', 0, 'waiting_approval', json_object('prompt', ?, 'requested_at', ?), ?)",
    )
    .bind(id)
    .bind(prompt)
    .bind(asked)
    .bind(asked)
    .execute(db.pool())
    .await
    .unwrap();
}
