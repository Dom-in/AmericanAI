use super::*;
use crate::fallback::breaker::BreakerPhase;
use crate::fallback::test_db::{Fixture, at, fixture};
use std::time::Duration;

fn cfg() -> BreakerConfig {
    BreakerConfig {
        jitter: 0.0,
        ..BreakerConfig::default()
    }
}

fn report(kind: FailureKind, retry_after: Option<u64>) -> FailureReport {
    FailureReport::new(kind, "boom").with_retry_after(retry_after.map(Duration::from_secs))
}

async fn fail(f: &Fixture, kind: FailureKind, retry_after: Option<u64>, now: &str) -> Vec<Breaker> {
    f.breakers
        .record_failure(
            f.account,
            ProviderKind::Mock,
            "m1",
            &report(kind, retry_after),
            at(now),
            &cfg(),
            0.0,
        )
        .await
        .unwrap()
}

fn find(rows: &[Breaker], scope: BreakerScope) -> &Breaker {
    rows.iter().find(|b| b.scope == scope).unwrap()
}

#[tokio::test]
async fn a_rate_limit_rests_the_model_for_retry_after_and_counts_against_the_account() {
    let f = fixture().await;
    let rows = fail(
        &f,
        FailureKind::RateLimited,
        Some(600),
        "2026-12-18T12:00:00Z",
    )
    .await;
    let model = find(&rows, BreakerScope::Model);
    assert!(model.tripped);
    assert_eq!(model.until, Some(at("2026-12-18T12:10:00Z")));
    assert_eq!(model.retry_after_ms, Some(600_000));
    let account = find(&rows, BreakerScope::Account);
    assert!(!account.tripped, "one failure does not open the account");
    assert_eq!(account.failures, 1);
    assert_eq!(f.breakers.all().await.unwrap().len(), 2);
}

#[tokio::test]
async fn repeated_failures_open_the_account_and_back_off_grows() {
    let f = fixture().await;
    fail(&f, FailureKind::Outage, None, "2026-12-18T12:00:00Z").await;
    fail(&f, FailureKind::Outage, None, "2026-12-18T12:00:20Z").await;
    let rows = fail(&f, FailureKind::Outage, None, "2026-12-18T12:00:40Z").await;
    let model = find(&rows, BreakerScope::Model);
    assert_eq!(
        (model.failures, model.until),
        (3, Some(at("2026-12-18T12:01:40Z")))
    );
    let account = find(&rows, BreakerScope::Account);
    assert!(
        account.tripped,
        "third consecutive failure opens the account"
    );
    assert_eq!(account.until, Some(at("2026-12-18T12:00:55Z")));
    let provider = find(&rows, BreakerScope::Provider);
    assert!(!provider.tripped && provider.account_id.is_none());
}

#[tokio::test]
async fn auth_opens_the_account_until_the_owner_acts() {
    let f = fixture().await;
    let rows = fail(&f, FailureKind::Auth, Some(5), "2026-12-18T12:00:00Z").await;
    let account = find(&rows, BreakerScope::Account);
    assert!(account.needs_owner && account.until.is_none());
    assert_eq!(
        account.phase(at("2030-01-01T00:00:00Z")),
        BreakerPhase::Open
    );
    f.breakers.clear_account(f.account).await.unwrap();
    assert!(f.breakers.all().await.unwrap().is_empty());
}

#[tokio::test]
async fn a_usage_limit_rests_the_account_for_the_long_wait() {
    let f = fixture().await;
    let rows = fail(&f, FailureKind::UsageLimit, None, "2026-12-18T12:00:00Z").await;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].until, Some(at("2026-12-18T13:00:00Z")));
    assert!(!rows[0].needs_owner);
}

#[tokio::test]
async fn half_open_admits_a_bounded_number_of_trials_and_success_closes() {
    let f = fixture().await;
    let c = cfg();
    fail(&f, FailureKind::RateLimited, None, "2026-12-18T12:00:00Z").await;
    let key = Breaker::key(BreakerScope::Model, f.account, ProviderKind::Mock, "m1");
    let during = at("2026-12-18T12:00:05Z");
    assert!(
        !f.breakers
            .claim_trial(BreakerScope::Model, &key, during, &c)
            .await
            .unwrap()
    );
    let after = at("2026-12-18T12:00:16Z");
    assert!(
        f.breakers
            .claim_trial(BreakerScope::Model, &key, after, &c)
            .await
            .unwrap()
    );
    assert!(
        !f.breakers
            .claim_trial(BreakerScope::Model, &key, after, &c)
            .await
            .unwrap(),
        "only one trial while half-open"
    );
    // A missing breaker is closed.
    assert!(
        f.breakers
            .claim_trial(BreakerScope::Provider, "mock", after, &c)
            .await
            .unwrap()
    );

    // The trial failed: open again, longer.
    let rows = fail(&f, FailureKind::RateLimited, None, "2026-12-18T12:00:16Z").await;
    let model = find(&rows, BreakerScope::Model);
    assert_eq!(
        (model.trials, model.until),
        (0, Some(at("2026-12-18T12:00:46Z")))
    );

    f.breakers
        .record_success(f.account, ProviderKind::Mock, "m1")
        .await
        .unwrap();
    assert!(
        f.breakers.all().await.unwrap().is_empty(),
        "success closes and resets"
    );
}

#[tokio::test]
async fn stale_counts_start_over_and_harmless_kinds_write_nothing() {
    let f = fixture().await;
    fail(&f, FailureKind::Outage, None, "2026-12-18T08:00:00Z").await;
    fail(&f, FailureKind::Outage, None, "2026-12-18T08:00:01Z").await;
    let rows = fail(&f, FailureKind::Outage, None, "2026-12-18T12:00:00Z").await;
    assert_eq!(find(&rows, BreakerScope::Account).failures, 1);
    assert!(
        fail(
            &f,
            FailureKind::ContextTooLong,
            None,
            "2026-12-18T12:00:00Z"
        )
        .await
        .is_empty()
    );
    assert!(
        fail(
            &f,
            FailureKind::InvalidRequest,
            None,
            "2026-12-18T12:00:00Z"
        )
        .await
        .is_empty()
    );
}

#[tokio::test]
async fn rows_go_with_their_account_and_corrupt_rows_are_reported() {
    let f = fixture().await;
    fail(&f, FailureKind::Outage, None, "2026-12-18T12:00:00Z").await;
    sqlx::query("DELETE FROM provider_accounts WHERE id = ?")
        .bind(f.account.to_string())
        .execute(f.db.pool())
        .await
        .unwrap();
    let left = f.breakers.all().await.unwrap();
    assert_eq!(left.len(), 1, "only the provider breaker remains");
    assert_eq!(left[0].scope, BreakerScope::Provider);

    sqlx::query(
        "INSERT INTO router_breakers (scope, scope_key, provider, state, failures, reason, message, updated_at)
         VALUES ('provider', 'x', 'mock', 'sideways', 1, 'outage', '', '2026-12-18T12:00:00Z')",
    )
    .execute(f.db.pool())
    .await
    .unwrap();
    assert!(matches!(
        f.breakers.all().await,
        Err(StorageError::Corrupt(_))
    ));
}
