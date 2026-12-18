//! Error rates by failure class and latency percentiles.

use super::*;

#[tokio::test]
async fn error_rate_by_failure_class() {
    let w = World::new().await;
    let acc = w.account("Main", "anthropic", None).await;
    for i in 0..6 {
        w.usage(UsageSeed::ok(acc, &format!("2026-03-02T1{i}:00:00Z"), 0.1))
            .await;
    }
    for (i, kind) in [
        "rate_limited",
        "rate_limited",
        "timeout",
        "auth",
        "brand_new_kind",
    ]
    .iter()
    .enumerate()
    {
        w.usage(UsageSeed::failed(
            acc,
            &format!("2026-03-03T1{i}:00:00Z"),
            kind,
        ))
        .await;
    }
    let e = w
        .svc
        .error_breakdown(&Filter::default(), &march())
        .await
        .unwrap();
    assert_eq!(e.requests.value, Some(11));
    assert_eq!(e.failed.value, Some(5));
    assert_eq!(e.error_rate.value, Some(5.0 / 11.0));
    assert_eq!(e.by_kind[0].kind.as_deref(), Some("rate_limited"));
    assert_eq!(e.by_kind[0].count, 2);
    assert_eq!(e.by_kind[0].last_at, Some(at("2026-03-03T11:00:00Z")));
    let class = |c: FailureClass| e.by_class.iter().find(|r| r.class == c).map(|r| r.count);
    assert_eq!(class(FailureClass::Transient), Some(3));
    assert_eq!(class(FailureClass::AccountUnavailable), Some(1));
    assert_eq!(
        class(FailureClass::Unclassified),
        Some(1),
        "an unknown kind is not forced into a class"
    );
    assert_eq!(class(FailureClass::Fatal), None);
}

#[tokio::test]
async fn latency_percentiles_come_from_successful_requests_only() {
    let w = World::new().await;
    let acc = w.account("Main", "anthropic", None).await;
    // 100 successful requests with latencies 10, 20, ..., 1000 ms.
    let mut tx = w.pool().begin().await.unwrap();
    for i in 1..=100i64 {
        sqlx::query(
            "INSERT INTO model_usage (id, at, account_id, model_id, latency_ms, success) VALUES (?, ?, ?, 'm', ?, 1)",
        )
        .bind(crate::seed::new_id())
        .bind(aai_storage::ts(at("2026-03-02T10:00:00Z") + chrono::Duration::seconds(i)))
        .bind(acc.to_string())
        .bind(i * 10)
        .execute(&mut *tx)
        .await
        .unwrap();
    }
    tx.commit().await.unwrap();
    // A slow failure must not move the percentiles.
    w.usage(UsageSeed::failed(acc, "2026-03-02T11:00:00Z", "timeout").latency(60_000))
        .await;

    let l = w.svc.latency(&Filter::default(), &march()).await.unwrap();
    let d = l.value.unwrap();
    assert_eq!(d.count, 100);
    assert_eq!(
        (d.min, d.p50, d.p90, d.p95, d.p99, d.max),
        (10.0, 500.0, 900.0, 950.0, 990.0, 1000.0)
    );
    assert_eq!(d.mean, 505.0);
    assert_eq!(l.basis, Basis::Computed { records: 100 });

    let none = w
        .svc
        .latency(
            &Filter::default(),
            &range("2025-01-01T00:00:00Z", "2025-02-01T00:00:00Z"),
        )
        .await
        .unwrap();
    assert_eq!(none.value, None);
}
