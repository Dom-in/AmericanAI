use super::*;
use crate::fallback::chain::ChainEntry;
use crate::fallback::test_db::{at, employee, fixture};
use aai_gateway::ProviderKind;

#[tokio::test]
async fn fallback_state_keeps_since_and_reason_until_ended() {
    let f = fixture().await;
    let ada = employee(&f.db).await;
    let preferred = ChainEntry::model("big")
        .on_provider(ProviderKind::Mock)
        .on_account(f.account)
        .target;
    let backup = ModelRef::new(f.account, "small");
    let (t0, t1) = (at("2026-12-18T12:00:00Z"), at("2026-12-18T12:30:00Z"));

    assert_eq!(f.states.get(ada).await.unwrap(), None);
    let StateChange::Entered(entered) = f
        .states
        .note_fallback(ada, &preferred, &backup, "big: rate limit", t0)
        .await
        .unwrap()
    else {
        panic!("expected a new fallback");
    };
    assert_eq!(
        (entered.since, entered.reason.as_str()),
        (t0, "big: rate limit")
    );
    assert_eq!(f.states.get(ada).await.unwrap(), Some(entered.clone()));

    let other = ModelRef::new(f.account, "tiny");
    let StateChange::Continued { state, previous } = f
        .states
        .note_fallback(ada, &preferred, &other, "ignored", t1)
        .await
        .unwrap()
    else {
        panic!("expected the same fallback to continue");
    };
    assert_eq!(previous, backup);
    assert_eq!(
        (state.since, state.reason.as_str()),
        (t0, "big: rate limit")
    );
    assert_eq!(state.current, other);

    // The owner changed the preferred option: a fresh fallback.
    let changed = ChainEntry::provider(ProviderKind::OpenAi).target;
    let StateChange::Entered(restarted) = f
        .states
        .note_fallback(ada, &changed, &other, "new", t1)
        .await
        .unwrap()
    else {
        panic!("expected a fresh fallback");
    };
    assert_eq!(restarted.since, t1);
    assert_eq!(f.states.get(ada).await.unwrap().unwrap().preferred, changed);

    assert_eq!(f.states.end_unless(ada, |_| true).await.unwrap(), None);
    assert_eq!(
        f.states.end_unless(ada, |_| false).await.unwrap(),
        Some(restarted)
    );
    assert_eq!(f.states.get(ada).await.unwrap(), None);
}

#[tokio::test]
async fn state_goes_with_its_employee_but_survives_its_current_account() {
    let f = fixture().await;
    let ada = employee(&f.db).await;
    f.states
        .note_fallback(
            ada,
            &ChainEntry::model("x").target,
            &ModelRef::new(f.account, "m"),
            "why",
            aai_core::now(),
        )
        .await
        .unwrap();
    sqlx::query("DELETE FROM provider_accounts WHERE id = ?")
        .bind(f.account.to_string())
        .execute(f.db.pool())
        .await
        .unwrap();
    assert!(
        f.states.get(ada).await.unwrap().is_some(),
        "since and reason are kept"
    );
    sqlx::query("DELETE FROM employees WHERE id = ?")
        .bind(ada.to_string())
        .execute(f.db.pool())
        .await
        .unwrap();
    assert_eq!(f.states.get(ada).await.unwrap(), None);
}
