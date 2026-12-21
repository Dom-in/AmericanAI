//! External CLI launches and chat answers count against the limits: their
//! tokens as the CLI reported them, unknown when it reported none, and their
//! cost always unknown (a CLI's own dollar figure is not billing data).

mod common;

use aai_budget::{Limit, Period};
use aai_core::id::{EmployeeId, TaskId};
use aai_storage::ts;
use common::{Fixture, at, dollars};

/// One launch of an external CLI for a run of `employee` on `task`.
async fn launch(
    f: &Fixture,
    employee: EmployeeId,
    task: Option<TaskId>,
    tokens: Option<(i64, i64)>,
) {
    let run = uuid::Uuid::now_v7().to_string();
    let when = ts(at("2026-03-10T09:00:00Z"));
    sqlx::query(
        "INSERT INTO agent_runs (id, employee_id, company_id, task_id, status, objective, state, created_at, updated_at)
         VALUES (?, ?, ?, ?, 'completed', 'work', '{}', ?, ?)",
    )
    .bind(&run)
    .bind(employee.to_string())
    .bind(f.company.to_string())
    .bind(task.map(|t| t.to_string()))
    .bind(&when)
    .bind(&when)
    .execute(f.db.pool())
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO ext_run_usage (id, run_id, agent_id, model_id, input_tokens, output_tokens,
             duration_ms, at, cli_estimate_usd) VALUES (?, ?, 'claude-code', NULL, ?, ?, 10, ?, 1.5)",
    )
    .bind(uuid::Uuid::now_v7().to_string())
    .bind(&run)
    .bind(tokens.map(|t| t.0))
    .bind(tokens.map(|t| t.1))
    .bind(&when)
    .execute(f.db.pool())
    .await
    .unwrap();
}

#[tokio::test]
async fn reported_cli_tokens_count_and_unreported_ones_are_unknown() {
    let f = Fixture::new().await;
    f.cap(
        f.company_scope(),
        Period::Monthly,
        Limit::Tokens { tokens: 10_000 },
    )
    .await;
    f.cap(
        f.alice_scope(),
        Period::Monthly,
        Limit::Tokens { tokens: 10_000 },
    )
    .await;
    launch(&f, f.alice, Some(f.task), Some((1_000, 200))).await;
    launch(&f, f.bob, None, Some((300, 100))).await;

    let company = f.gate.status(f.company, None).await.unwrap();
    let c = &company[0];
    assert_eq!((c.recorded, c.unknown_requests), (1_600, 0));
    let alice = f.gate.status(f.company, Some(f.alice)).await.unwrap();
    let own = alice
        .iter()
        .find(|r| r.cap.scope.employee.is_some())
        .unwrap();
    assert_eq!((own.recorded, own.unknown_requests), (1_200, 0));

    // A launch that reported no tokens is counted as unknown, never as zero.
    launch(&f, f.alice, None, None).await;
    let c = &f.gate.status(f.company, None).await.unwrap()[0];
    assert_eq!((c.recorded, c.unknown_requests), (1_600, 1));
}

#[tokio::test]
async fn a_cli_launch_has_no_known_cost() {
    let f = Fixture::new().await;
    f.cap(f.company_scope(), Period::Monthly, dollars(10)).await;
    launch(&f, f.alice, Some(f.task), Some((1_000, 200))).await;
    let c = &f.gate.status(f.company, None).await.unwrap()[0];
    assert_eq!(
        (c.recorded, c.unknown_requests),
        (0, 1),
        "the CLI's own $1.50 estimate is not counted as spending"
    );
}

/// One chat answer an external CLI wrote for `employee`.
async fn chat_answer(f: &Fixture, employee: EmployeeId, tokens: Option<(i64, i64)>, ran: bool) {
    let when = ts(at("2026-03-11T09:00:00Z"));
    sqlx::query(
        "INSERT INTO chat_replies (id, employee_id, company_id, path, with_person, state, started_at, ended_at,
             agent_id, input_tokens, output_tokens, reported_cost_usd, duration_ms)
         VALUES (?, ?, ?, 'cli', 'owner', 'done', ?, ?, ?, ?, ?, 0.02, 10)",
    )
    .bind(uuid::Uuid::now_v7().to_string())
    .bind(employee.to_string())
    .bind(f.company.to_string())
    .bind(&when)
    .bind(&when)
    // An answer that never started has no usage recorded at all.
    .bind(ran.then_some("claude-code"))
    .bind(tokens.map(|t| t.0))
    .bind(tokens.map(|t| t.1))
    .execute(f.db.pool())
    .await
    .unwrap();
}

#[tokio::test]
async fn chat_answers_count_what_the_cli_reported() {
    let f = Fixture::new().await;
    f.cap(
        f.company_scope(),
        Period::Monthly,
        Limit::Tokens { tokens: 10_000 },
    )
    .await;
    chat_answer(&f, f.alice, Some((700, 300)), true).await;
    chat_answer(&f, f.alice, None, false).await;
    let c = &f.gate.status(f.company, None).await.unwrap()[0];
    assert_eq!((c.recorded, c.unknown_requests), (1_000, 0));
    // Reported nothing: unknown, never zero.
    chat_answer(&f, f.bob, None, true).await;
    let c = &f.gate.status(f.company, None).await.unwrap()[0];
    assert_eq!((c.recorded, c.unknown_requests), (1_000, 1));
}

#[tokio::test]
async fn a_chat_answer_has_no_known_cost() {
    let f = Fixture::new().await;
    f.cap(f.company_scope(), Period::Monthly, dollars(10)).await;
    chat_answer(&f, f.alice, Some((700, 300)), true).await;
    let c = &f.gate.status(f.company, None).await.unwrap()[0];
    assert_eq!((c.recorded, c.unknown_requests), (0, 1));
}

/// S140: an answer that was started but never reported (stopped, crashed, the
/// app closed) counts as one use of unknown size, and a chat answer stays in
/// the company's total after its employee is deleted.
#[tokio::test]
async fn an_unreported_answer_counts_and_stays_after_its_employee_is_deleted() {
    let f = Fixture::new().await;
    f.cap(
        f.company_scope(),
        Period::Monthly,
        Limit::Tokens { tokens: 10_000 },
    )
    .await;
    chat_answer(&f, f.bob, Some((700, 300)), true).await;
    // Started, never reported: no tokens, no duration.
    chat_answer(&f, f.bob, None, true).await;
    let c = &f.gate.status(f.company, None).await.unwrap()[0];
    assert_eq!((c.recorded, c.unknown_requests), (1_000, 1));

    sqlx::query("PRAGMA foreign_keys = OFF")
        .execute(f.db.pool())
        .await
        .unwrap();
    sqlx::query("DELETE FROM employees WHERE id = ?")
        .bind(f.bob.to_string())
        .execute(f.db.pool())
        .await
        .unwrap();
    let c = &f.gate.status(f.company, None).await.unwrap()[0];
    assert_eq!(
        (c.recorded, c.unknown_requests),
        (1_000, 1),
        "the company's total keeps what a deleted employee used"
    );
}
