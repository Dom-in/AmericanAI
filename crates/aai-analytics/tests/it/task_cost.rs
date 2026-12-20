//! One task's recorded spend, and the usage of finished tasks like it.

use crate::seed::{TaskSeed, UsageSeed, World};

async fn cache(w: &World, read: i64, write: i64) {
    sqlx::query("UPDATE model_usage SET cache_read_tokens = ?, cache_write_tokens = ?")
        .bind(read)
        .bind(write)
        .execute(w.pool())
        .await
        .unwrap();
}

#[tokio::test]
async fn spend_counts_priced_unpriced_local_and_failed_requests_apart() {
    let w = World::new().await;
    let cloud = w.account("Cloud", "anthropic", None).await;
    let home = w.account("Home", "ollama", None).await;
    w.model(home, "llama", "local").await;
    let task = w.task(TaskSeed::new("Write", "in_progress")).await;
    let other = w.task(TaskSeed::new("Other", "in_progress")).await;
    let at = "2026-03-10T10:00:00Z";
    w.usage(UsageSeed::ok(cloud, at, 0.25).task(task)).await;
    w.usage(UsageSeed::ok(cloud, at, 0.5).task(task)).await;
    w.usage(UsageSeed::unpriced(cloud, at).task(task)).await;
    w.usage(UsageSeed::ok(home, at, 0.0).model("llama").task(task))
        .await;
    w.usage(UsageSeed::failed(cloud, at, "rate_limited").task(task))
        .await;
    w.usage(UsageSeed::ok(cloud, at, 9.0).task(other)).await;
    cache(&w, 100, 20).await;

    let s = w.svc.task_spend(task).await.unwrap();
    assert_eq!(s.requests, 5);
    assert_eq!(s.failures, 1);
    assert_eq!(s.known_cost_usd, 0.75);
    assert_eq!(s.priced_requests, 2);
    assert_eq!(s.unpriced_requests, 1);
    assert!(
        !s.cost_complete(),
        "an unpriced request makes the cost a lower bound"
    );
    assert_eq!(s.local_requests, 1);
    assert_eq!((s.input_tokens, s.output_tokens), (4_000, 800));
    assert_eq!((s.cache_read_tokens, s.cache_write_tokens), (500, 100));
}

#[tokio::test]
async fn a_task_without_requests_has_spent_nothing_known() {
    let w = World::new().await;
    let task = w.task(TaskSeed::new("Write", "ready")).await;
    let s = w.svc.task_spend(task).await.unwrap();
    assert_eq!(s.requests, 0);
    assert_eq!(s.known_cost_usd, 0.0);
    assert!(s.cost_complete());
}

#[tokio::test]
async fn history_uses_finished_tasks_with_fully_reported_tokens() {
    let w = World::new().await;
    let acc = w.account("Cloud", "anthropic", None).await;
    let me = w.task(TaskSeed::new("New", "ready")).await;
    assert_eq!(w.svc.similar_task_usage(me, 20).await.unwrap(), None);

    let small = w
        .task(TaskSeed::new("Small", "completed").completed("2026-03-02T10:00:00Z"))
        .await;
    let big = w
        .task(TaskSeed::new("Big", "completed").completed("2026-03-03T10:00:00Z"))
        .await;
    // Not finished, or missing token counts: left out.
    let open = w.task(TaskSeed::new("Open", "in_progress")).await;
    let gaps = w
        .task(TaskSeed::new("Gaps", "completed").completed("2026-03-04T10:00:00Z"))
        .await;
    let at = "2026-03-01T10:00:00Z";
    w.usage(UsageSeed::ok(acc, at, 0.1).task(small)).await;
    for _ in 0..3 {
        w.usage(UsageSeed::ok(acc, at, 0.1).task(big)).await;
    }
    w.usage(UsageSeed::failed(acc, at, "server").task(big))
        .await;
    w.usage(UsageSeed::ok(acc, at, 0.1).task(open)).await;
    w.usage(UsageSeed {
        tokens: None,
        ..UsageSeed::ok(acc, at, 0.1).task(gaps)
    })
    .await;

    let h = w.svc.similar_task_usage(me, 20).await.unwrap().unwrap();
    assert_eq!(h.tasks, 2);
    assert_eq!((h.input_tokens.min, h.input_tokens.max), (1_000.0, 3_000.0));
    assert_eq!((h.output_tokens.min, h.output_tokens.max), (200.0, 600.0));
    assert_eq!(
        (h.requests.min, h.requests.max),
        (1.0, 3.0),
        "failed requests are not counted"
    );

    // A task that does not exist yet learns from the same ones.
    let same = w.svc.category_usage(w.company, "other", 20).await.unwrap();
    assert_eq!(same, Some(h));
    let none = w.svc.category_usage(w.company, "bug", 20).await.unwrap();
    assert_eq!(none, None);

    // The newest first: a limit of one keeps the task finished last.
    let h = w.svc.similar_task_usage(me, 1).await.unwrap().unwrap();
    assert_eq!((h.tasks, h.requests.max), (1, 3.0));
}
