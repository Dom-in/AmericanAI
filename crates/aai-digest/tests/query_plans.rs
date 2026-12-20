//! Every digest statement keeps using indexes on a busy database, in the
//! style of `crates/aai-storage/tests/query_plans.rs`:
//!
//! - no plain `SCAN` of a table that grows with the workforce (walking an
//!   index in order, `SCAN x USING INDEX`, is allowed: it stops at LIMIT);
//! - where a case names an index, that index serves it;
//! - every statement is a bounded, read-only `SELECT`.
//!
//! Each statement is also run with the public API against the same rows.

use aai_digest::{AttentionOptions, BadgeOptions, DigestReader, OWNER, TodayOptions, sql};
use aai_storage::Db;
use aai_storage::sqlx::{self, AssertSqlSafe, Row};
use chrono::NaiveDate;

const LARGE: &[&str] = &[
    "tasks",
    "task_status_history",
    "agent_runs",
    "tool_approvals",
    "automation_runs",
    "automation_step_runs",
    "employee_questions",
    "planner_sessions",
    "assistant_proposals",
    "comms_inbox",
    "comms_messages",
    "notifications",
    "model_usage",
    "employees",
];

/// Aliases used in `sql.rs`. `x` and `u` over a subquery are scans of a
/// bounded, materialised result; their inner statements are checked by
/// their own plan lines.
fn table_of(alias: &str) -> &str {
    match alias {
        "a" => "tool_approvals",
        "g" => "automation_runs",
        "q" => "automation_step_runs",
        "o" => "employee_questions",
        "s" => "planner_sessions",
        "p" => "assistant_proposals",
        "i" => "comms_inbox",
        "m" => "comms_messages",
        "t" => "tasks",
        "r" | "n" => "agent_runs or notifications",
        "h" => "task_status_history",
        "e" => "employees",
        other => other,
    }
}

/// Indexes the hot statements must use.
fn expected_index(name: &str) -> Option<&'static str> {
    Some(match name {
        "ATTN_APPROVALS" | "BADGE_APPROVALS" => "idx_tool_approvals_status",
        "ATTN_AUTOMATIONS" | "BADGE_AUTOMATIONS" => "idx_automation_runs_status",
        "ATTN_QUESTIONS" | "BADGE_QUESTIONS" => "idx_employee_questions_status",
        "ATTN_PLANS" | "BADGE_PLANS" => "idx_planner_sessions_company",
        "ATTN_PROPOSALS" | "BADGE_PROPOSALS" => "idx_assistant_proposals_conversation",
        "ATTN_INBOX" | "BADGE_INBOX" => "idx_comms_inbox_recipient",
        "ATTN_TASKS" => "idx_tasks_status_created",
        "TODAY_ENTERED" | "TODAY_REVIEWS" => "idx_analytics_task_history_to",
        "TODAY_SPEND" | "TODAY_SPEND_BY_COMPANY" => "idx_usage_at",
        _ => return None,
    })
}

const SEED: &[&str] = &[
    "WITH RECURSIVE n(i) AS (SELECT 0 UNION ALL SELECT i + 1 FROM n WHERE i < 9)
     INSERT INTO companies (id, name, created_at, updated_at)
     SELECT 'c' || i, 'Company ' || i, '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z' FROM n",
    "WITH RECURSIVE n(i) AS (SELECT 0 UNION ALL SELECT i + 1 FROM n WHERE i < 299)
     INSERT INTO employees (id, company_id, name, title, role_kind, status, created_at)
     SELECT 'e' || i, 'c' || (i % 10), 'Employee ' || i, 'Engineer', 'specialist', 'active', '2026-01-01T00:00:00Z' FROM n",
    "WITH RECURSIVE n(i) AS (SELECT 0 UNION ALL SELECT i + 1 FROM n WHERE i < 4999)
     INSERT INTO tasks (id, company_id, assignee_id, title, priority, status, created_at, updated_at, completed_at)
     SELECT 't' || i, 'c' || (i % 10), 'e' || (i % 300), 'Task ' || i, 'medium',
            CASE i % 8 WHEN 0 THEN 'reviewing' WHEN 1 THEN 'blocked' WHEN 2 THEN 'failed' WHEN 3 THEN 'in_progress' ELSE 'completed' END,
            strftime('%Y-%m-%dT%H:%M:%fZ', '2026-01-01', '+' || i || ' minutes'),
            strftime('%Y-%m-%dT%H:%M:%fZ', '2026-01-01', '+' || i || ' minutes'),
            CASE WHEN i % 8 >= 4 THEN strftime('%Y-%m-%dT%H:%M:%fZ', '2026-01-02', '+' || i || ' minutes') END
     FROM n",
    "WITH RECURSIVE n(i) AS (SELECT 0 UNION ALL SELECT i + 1 FROM n WHERE i < 19999)
     INSERT INTO task_status_history (task_id, company_id, from_status, to_status, at, actor, cause)
     SELECT 't' || (i % 5000), 'c' || ((i % 5000) % 10), 'reviewing',
            CASE i % 4 WHEN 0 THEN 'failed' WHEN 1 THEN 'completed' WHEN 2 THEN 'blocked' ELSE 'in_progress' END,
            strftime('%Y-%m-%dT%H:%M:%fZ', '2026-01-01', '+' || i || ' minutes'), '{\"kind\":\"owner\"}', 'seed'
     FROM n",
    "WITH RECURSIVE n(i) AS (SELECT 0 UNION ALL SELECT i + 1 FROM n WHERE i < 4999)
     INSERT INTO agent_runs (id, employee_id, company_id, task_id, status, objective, state, created_at, updated_at, finished_at)
     SELECT 'r' || i, 'e' || (i % 300), 'c' || (i % 10), 't' || i,
            CASE i % 10 WHEN 0 THEN 'working' WHEN 1 THEN 'failed' WHEN 2 THEN 'blocked' ELSE 'completed' END, 'objective', '{}',
            strftime('%Y-%m-%dT%H:%M:%fZ', '2026-01-01', '+' || i || ' minutes'),
            strftime('%Y-%m-%dT%H:%M:%fZ', '2026-01-01', '+' || (i + 5) || ' minutes'),
            strftime('%Y-%m-%dT%H:%M:%fZ', '2026-01-01', '+' || (i + 5) || ' minutes')
     FROM n",
    "WITH RECURSIVE n(i) AS (SELECT 0 UNION ALL SELECT i + 1 FROM n WHERE i < 1999)
     INSERT INTO tool_approvals (id, tool, tool_version, arguments, args_digest, summary, risk, effect, run_id,
                                 employee_id, company_id, workspace_root, status, created_at)
     SELECT 'a' || i, 'fs.write', '1', '{}', 'd', 'Write', 'low', 'write', 'r' || i, 'e' || (i % 300), 'c' || (i % 10), '/w',
            CASE WHEN i % 20 = 0 THEN 'pending' ELSE 'executed' END,
            strftime('%Y-%m-%dT%H:%M:%fZ', '2026-01-01', '+' || i || ' minutes')
     FROM n",
    "WITH RECURSIVE n(i) AS (SELECT 0 UNION ALL SELECT i + 1 FROM n WHERE i < 1999)
     INSERT INTO employee_questions (id, company_id, employee_id, task_id, run_id, question, choices, recommended,
                                     recommended_reason, asked_at, status, answer_choice, answered_by, answered_at)
     SELECT 'q' || i, 'c' || (i % 10), 'e' || (i % 300), 't' || i, 'r' || i, 'Which one?', '[]', 0, 'why',
            strftime('%Y-%m-%dT%H:%M:%fZ', '2026-01-01', '+' || i || ' minutes'),
            CASE WHEN i % 20 = 0 THEN 'open' ELSE 'answered' END, 0, 'user:u', '2026-02-01T00:00:00Z'
     FROM n",
    "WITH RECURSIVE n(i) AS (SELECT 0 UNION ALL SELECT i + 1 FROM n WHERE i < 499)
     INSERT INTO automation_workflows (id, company_id, name, trigger_kind, version, definition, created_at, updated_at)
     SELECT 'w' || i, 'c' || (i % 10), 'Automation ' || i, 'manual', 1, '{}', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z' FROM n",
    "WITH RECURSIVE n(i) AS (SELECT 0 UNION ALL SELECT i + 1 FROM n WHERE i < 1999)
     INSERT INTO automation_runs (id, workflow_id, workflow_version, company_id, trigger_kind, trigger, status, current_step, created_at)
     SELECT 'g' || i, 'w' || (i % 500), 1, 'c' || (i % 10), 'manual', '{}',
            CASE WHEN i % 100 = 0 THEN 'waiting_approval' ELSE 'succeeded' END, CASE WHEN i % 100 = 0 THEN 'ask' END,
            strftime('%Y-%m-%dT%H:%M:%fZ', '2026-01-01', '+' || i || ' minutes') FROM n",
    "INSERT INTO automation_step_runs (run_id, step_id, seq, status, approval, started_at)
     SELECT id, 'ask', 0, 'waiting_approval', '{\"prompt\":\"Go on?\"}', created_at FROM automation_runs",
    "WITH RECURSIVE n(i) AS (SELECT 0 UNION ALL SELECT i + 1 FROM n WHERE i < 499)
     INSERT INTO planner_sessions (id, company_id, objective, status, request, created_at, updated_at)
     SELECT 's' || i, 'c' || (i % 10), 'Objective', CASE WHEN i % 25 = 0 THEN 'awaiting_approval' ELSE 'applied' END, '{}',
            '2026-01-01T00:00:00.000000Z', '2026-01-01T00:00:00.000000Z' FROM n",
    "WITH RECURSIVE n(i) AS (SELECT 0 UNION ALL SELECT i + 1 FROM n WHERE i < 19)
     INSERT INTO assistant_conversations (id, title, created_at, updated_at)
     SELECT 'v' || i, 'Conversation', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z' FROM n",
    "WITH RECURSIVE n(i) AS (SELECT 0 UNION ALL SELECT i + 1 FROM n WHERE i < 999)
     INSERT INTO assistant_proposals (id, conversation_id, actions, reason, status, created_at)
     SELECT 'p' || i, 'v' || (i % 20), '[]', 'split', CASE WHEN i % 50 = 0 THEN 'open' ELSE 'confirmed' END,
            '2026-01-01T00:00:00.000000Z' FROM n",
    "WITH RECURSIVE n(i) AS (SELECT 0 UNION ALL SELECT i + 1 FROM n WHERE i < 99)
     INSERT INTO comms_channels (id, company_id, kind, name, created_by, created_at)
     SELECT 'ch' || i, 'c' || (i % 10), 'team', 'Channel ' || i, 'owner', '2026-01-01T00:00:00Z' FROM n",
    "WITH RECURSIVE n(i) AS (SELECT 0 UNION ALL SELECT i + 1 FROM n WHERE i < 9999)
     INSERT INTO comms_messages (id, channel_id, author, kind, body, created_at)
     SELECT 'm' || i, 'ch' || (i % 100), 'employee:e' || (i % 300), 'text', 'hello ' || i,
            strftime('%Y-%m-%dT%H:%M:%fZ', '2026-01-01', '+' || i || ' minutes') FROM n",
    "WITH RECURSIVE n(i) AS (SELECT 0 UNION ALL SELECT i + 1 FROM n WHERE i < 4999)
     INSERT INTO comms_inbox (recipient, reason, message_id, channel_id, created_at, handled_at)
     SELECT CASE WHEN i % 3 = 0 THEN 'owner' ELSE 'employee:e' || (i % 300) END, 'mention', 'm' || (i * 2),
            'ch' || ((i * 2) % 100), '2026-01-01T00:00:00.000000Z',
            CASE WHEN i % 5 = 0 THEN NULL ELSE '2026-01-02T00:00:00.000000Z' END FROM n",
    "WITH RECURSIVE n(i) AS (SELECT 0 UNION ALL SELECT i + 1 FROM n WHERE i < 1999)
     INSERT INTO notifications (id, kind, severity, title, task_id, company_id, dedupe_key, created_at, read_at, dismissed_at)
     SELECT 'n' || i, 'task_failed', 2, 'Task failed', 't' || i, 'c' || (i % 10), 'd' || i,
            strftime('%Y-%m-%dT%H:%M:%fZ', '2026-01-01', '+' || i || ' minutes'),
            CASE WHEN i % 4 = 0 THEN NULL ELSE '2026-02-01T00:00:00Z' END,
            CASE WHEN i % 3 = 0 THEN '2026-02-01T00:00:00Z' END FROM n",
    "WITH RECURSIVE n(i) AS (SELECT 0 UNION ALL SELECT i + 1 FROM n WHERE i < 4999)
     INSERT INTO model_usage (id, at, account_id, model_id, employee_id, task_id, latency_ms, success, cost_usd)
     SELECT 'u' || i, strftime('%Y-%m-%dT%H:%M:%fZ', '2026-01-01', '+' || i || ' minutes'), 'acc', 'model',
            'e' || (i % 300), 't' || i, 100, 1, CASE WHEN i % 2 = 0 THEN 0.01 END FROM n",
];

async fn busy_db() -> Db {
    let db = Db::open_in_memory().await.unwrap();
    for s in SEED {
        sqlx::query(AssertSqlSafe(s.to_string()))
            .execute(db.pool())
            .await
            .unwrap_or_else(|e| panic!("seed failed: {e}\n{s}"));
    }
    db
}

async fn plan(db: &Db, statement: &str) -> Vec<String> {
    // EXPLAIN QUERY PLAN does not evaluate parameters; NULL stands in for each.
    sqlx::query(AssertSqlSafe(format!("EXPLAIN QUERY PLAN {statement}")))
        .fetch_all(db.pool())
        .await
        .unwrap_or_else(|e| panic!("EXPLAIN failed: {e}\n{statement}"))
        .iter()
        .map(|r| r.get::<String, _>("detail"))
        .collect()
}

fn problems(name: &str, plan: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    // Subqueries run as co-routines or materialised tables: scanning their
    // bounded result is fine; their own lines are checked separately.
    let subqueries: Vec<&str> = plan
        .iter()
        .filter_map(|l| {
            l.strip_prefix("CO-ROUTINE ")
                .or_else(|| l.strip_prefix("MATERIALIZE "))
        })
        .map(|l| l.split_whitespace().next().unwrap_or(""))
        .collect();
    for line in plan {
        if let Some(rest) = line.strip_prefix("SCAN ") {
            let alias = rest.split_whitespace().next().unwrap_or("");
            if subqueries.contains(&alias) {
                continue;
            }
            let table = table_of(alias);
            let large = LARGE.iter().any(|t| table.split(" or ").any(|x| x == *t));
            if large && !rest.contains(" USING ") {
                out.push(format!("full scan of {table}: {line}"));
            }
        }
    }
    if let Some(index) = expected_index(name)
        && !plan.iter().any(|l| l.contains(index))
    {
        out.push(format!("does not use {index}"));
    }
    out
}

#[tokio::test]
async fn every_statement_is_a_bounded_read() {
    for (name, statement) in sql::ALL {
        let upper = statement.to_ascii_uppercase();
        assert!(
            upper.trim_start().starts_with("SELECT"),
            "{name} is not a SELECT"
        );
        assert!(upper.contains("LIMIT ?"), "{name} has no bound LIMIT");
        for word in [
            "INSERT ", "UPDATE ", "DELETE ", "REPLACE ", "DROP ", "PRAGMA ",
        ] {
            assert!(!upper.contains(word), "{name} contains {word}");
        }
    }
}

#[tokio::test]
async fn digest_statements_use_indexes() {
    let db = busy_db().await;
    let mut failures = Vec::new();
    for (name, statement) in sql::ALL {
        let plan = plan(&db, statement).await;
        let found = problems(name, &plan);
        if !found.is_empty() {
            failures.push(format!(
                "{name}\n  {}\n  plan: {plan:#?}",
                found.join("\n  ")
            ));
        }
    }
    assert!(
        failures.is_empty(),
        "digest queries lost their indexes:\n{}",
        failures.join("\n")
    );
}

#[tokio::test]
async fn the_detector_catches_a_full_scan() {
    let db = busy_db().await;
    let plan = plan(&db, "SELECT id FROM tool_approvals WHERE summary = 'x'").await;
    assert!(!problems("unindexed", &plan).is_empty(), "{plan:?}");
}

#[tokio::test]
async fn the_public_api_runs_on_a_busy_database() {
    let db = busy_db().await;
    let reader = DigestReader::new(&db);
    let now = "2026-01-04T12:00:00Z".parse().unwrap();
    let items = reader
        .needs_attention(OWNER, now, &AttentionOptions::default())
        .await
        .unwrap();
    assert_eq!(items.len(), AttentionOptions::default().max_items);
    let badges = reader
        .badges(OWNER, &BadgeOptions::default())
        .await
        .unwrap();
    assert!(badges.waiting_on_you.count > 0);
    let day = NaiveDate::from_ymd_opt(2026, 1, 2).unwrap();
    let today = reader
        .today(OWNER, day, 0, &TodayOptions::default())
        .await
        .unwrap();
    assert!(today.completed.count.count > 0);
    assert!(today.spend.calls.count > 0);
    assert_eq!(today.spend.pricing, aai_digest::Pricing::PartlyPriced);
}
