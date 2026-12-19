//! Provider retry-after and the SQL status filter.

use super::*;

#[tokio::test]
async fn a_provider_retry_after_is_kept_on_a_run_waiting_for_a_model() {
    let limited = ModelFailure::new(
        FailureKind::Transient,
        "rate_limited",
        "rate limited (retry after 90s)",
    )
    .with_retry_after(Some(Duration::from_secs(90)));
    let r = rig(vec![Reply::Fail(limited)]).await;
    let run = r.engine.start(start()).await.unwrap();
    let before = aai_core::now();
    let rep = r.engine.run(run.id).await.unwrap();
    assert_eq!(rep.run.status, AgentStatus::WaitingForResources);
    let at = rep
        .run
        .state
        .retry_at
        .expect("the provider's retry-after is kept");
    let wait = (at - before).num_seconds();
    assert!((89..=91).contains(&wait), "{wait}");

    // Without one, nothing is invented.
    let r = rig(vec![Reply::Fail(ModelFailure::new(
        FailureKind::Transient,
        "server_error",
        "500",
    ))])
    .await;
    let run = r.engine.start(start()).await.unwrap();
    let rep = r.engine.run(run.id).await.unwrap();
    assert_eq!(rep.run.status, AgentStatus::WaitingForResources);
    assert_eq!(rep.run.state.retry_at, None);
}

// ---- status filter -----------------------------------------------------------

#[tokio::test]
async fn listing_by_status_reads_only_matching_runs() {
    let r = rig(vec![]).await;
    let a = r.engine.start(start()).await.unwrap();
    let b = r.engine.start(start()).await.unwrap();
    let done = r.engine.run(b.id).await.unwrap().run;
    assert_eq!(done.status, AgentStatus::Completed);

    // A damaged run in a status nobody asked for must not break the listing:
    // only matching rows are read, in SQL.
    sqlx::query("UPDATE agent_runs SET state='not json' WHERE id=?")
        .bind(b.id.to_string())
        .execute(r.db.pool())
        .await
        .unwrap();

    let available = r
        .engine
        .store()
        .list_by_statuses(&[AgentStatus::Available, AgentStatus::Paused])
        .await
        .unwrap();
    assert_eq!(available.iter().map(|r| r.id).collect::<Vec<_>>(), [a.id]);
    assert!(
        r.engine
            .store()
            .list_by_statuses(&[])
            .await
            .unwrap()
            .is_empty()
    );
    assert!(
        r.engine
            .store()
            .list_by_statuses(&[AgentStatus::Completed])
            .await
            .is_err(),
        "the damaged run is still reported when asked for"
    );
}
