//! External CLI launches count against the limits: their tokens as the CLI
//! reported them, unknown when it reported none, and their cost always
//! unknown (a CLI's own dollar figure is not billing data).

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
