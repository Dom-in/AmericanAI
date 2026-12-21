//! What an automation's past runs cost: the basis of the schedule forecast.

use crate::seed::{TaskSeed, UsageSeed, World, new_id};
use aai_analytics::schedule_cost::{HISTORY_RUNS, estimate};
use aai_core::id::TaskId;
use uuid::Uuid;

async fn workflow(w: &World) -> Uuid {
    let id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO automation_workflows (id, company_id, name, enabled, trigger_kind, version, definition, created_at, updated_at)
         VALUES (?, ?, 'Nightly', 1, 'schedule', 1, '{}', '2026-03-01T00:00:00Z', '2026-03-01T00:00:00Z')",
    )
    .bind(id.to_string())
    .bind(w.company.to_string())
    .execute(w.pool())
    .await
    .unwrap();
    id
}

/// A run that finished at `finished` with `status`, whose steps output these tasks.
async fn run(
    w: &World,
    wf: Uuid,
    status: &str,
    finished: Option<&str>,
    tasks: &[TaskId],
) -> String {
    let id = new_id();
    sqlx::query(
        "INSERT INTO automation_runs (id, workflow_id, workflow_version, trigger_kind, trigger, status, created_at, finished_at)
         VALUES (?, ?, 1, 'schedule', '{}', ?, '2026-03-01T00:00:00Z', ?)",
    )
    .bind(&id)
    .bind(wf.to_string())
    .bind(status)
    .bind(finished)
    .execute(w.pool())
    .await
    .unwrap();
    // Two steps name the same task (create, then start): counted once.
    for (seq, task) in tasks.iter().flat_map(|t| [t, t]).enumerate() {
        sqlx::query(
            "INSERT INTO automation_step_runs (run_id, step_id, seq, status, output, started_at)
             VALUES (?, ?, ?, 'succeeded', ?, '2026-03-01T00:00:00Z')",
        )
        .bind(&id)
        .bind(format!("s{seq}"))
        .bind(seq as i64)
        .bind(serde_json::json!({"task_id": task.to_string()}).to_string())
        .execute(w.pool())
        .await
        .unwrap();
    }
    id
}

#[tokio::test]
async fn an_automation_that_never_ran_has_no_history_and_no_estimate() {
    let w = World::new().await;
    let wf = workflow(&w).await;
    let costs = w.svc.automation_run_costs(wf, HISTORY_RUNS).await.unwrap();
    assert!(costs.is_empty());
    assert_eq!(estimate(&costs, 30), None);
}

#[tokio::test]
async fn run_costs_come_from_the_tasks_each_run_worked_on() {
    let w = World::new().await;
    let acc = w.account("Cloud", "anthropic", None).await;
    let wf = workflow(&w).await;
    let at = "2026-03-10T10:00:00Z";
    let cheap = w.task(TaskSeed::new("Cheap", "completed")).await;
    let dear = w.task(TaskSeed::new("Dear", "completed")).await;
    let unknown = w.task(TaskSeed::new("Unknown", "completed")).await;
    w.usage(UsageSeed::ok(acc, at, 0.25).task(cheap)).await;
    w.usage(UsageSeed::ok(acc, at, 1.0).task(dear)).await;
    w.usage(UsageSeed::ok(acc, at, 0.5).task(dear)).await;
    w.usage(UsageSeed::unpriced(acc, at).task(unknown)).await;

    let a = run(&w, wf, "succeeded", Some("2026-03-02T00:00:00Z"), &[cheap]).await;
    let b = run(&w, wf, "failed", Some("2026-03-03T00:00:00Z"), &[dear]).await;
    let c = run(
        &w,
        wf,
        "succeeded",
        Some("2026-03-04T00:00:00Z"),
        &[unknown],
    )
    .await;
    let quiet = run(
        &w,
        wf,
        "succeeded_silently",
        Some("2026-03-05T00:00:00Z"),
        &[],
    )
    .await;
    // Not finished, or cancelled before doing anything: no basis.
    run(&w, wf, "running", None, &[dear]).await;
    run(&w, wf, "cancelled", Some("2026-03-06T00:00:00Z"), &[]).await;

    let costs = w.svc.automation_run_costs(wf, HISTORY_RUNS).await.unwrap();
    let ids: Vec<&str> = costs.iter().map(|r| r.run_id.as_str()).collect();
    assert_eq!(
        ids,
        [quiet.as_str(), c.as_str(), b.as_str(), a.as_str()],
        "newest first"
    );
    let by_id = |id: &str| costs.iter().find(|r| r.run_id == id).unwrap();
    assert_eq!(by_id(&a).cost_usd, 0.25);
    assert_eq!(by_id(&b).cost_usd, 1.5);
    assert_eq!(by_id(&quiet).cost_usd, 0.0);
    assert!(
        !by_id(&c).complete(),
        "an unpriced request makes the cost unknown"
    );

    let e = estimate(&costs, 30).unwrap();
    assert_eq!((e.runs, e.runs_left_out), (3, 1));
    assert_eq!((e.per_run_low_usd, e.per_run_high_usd), (0.0, 1.5));
    assert_eq!(e.monthly_high_usd, 45.0);

    // The limit keeps only the newest runs.
    let two = w.svc.automation_run_costs(wf, 2).await.unwrap();
    assert_eq!(two.len(), 2);
}
