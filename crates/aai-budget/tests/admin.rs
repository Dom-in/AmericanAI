//! Setting caps and resolving incidents.

mod common;

use aai_budget::{
    BudgetError, Currency, Decision, Estimate, IncidentId, IncidentKind, Limit, Metric, Money,
    Origin, Period, Resolution, ResolutionKind, Scope,
};
use common::{Fixture, dollars};

const FREE: Estimate = Estimate {
    cost_micros: Some(0),
    tokens: 0,
};

/// Spend the company's $10 cap and return the hard-stop incident.
async fn stopped(f: &Fixture) -> IncidentId {
    f.cap(f.company_scope(), Period::Monthly, dollars(10)).await;
    f.spend(f.alice, 10.0).await;
    match f
        .gate
        .check(f.company, Some(f.alice), Origin::Unattended, FREE)
        .await
        .unwrap()
    {
        Decision::Block { incidents, .. } => incidents[0].id,
        d => panic!("{d:?}"),
    }
}

#[tokio::test]
async fn a_cap_below_what_is_spent_is_refused() {
    let f = Fixture::new().await;
    f.spend(f.alice, 3.0).await;
    let e = f
        .gate
        .set_cap(f.company_scope(), Period::Monthly, dollars(2), &f.owner)
        .await
        .unwrap_err();
    assert!(matches!(e, BudgetError::CapBelowSpend { .. }), "{e}");
    assert!(e.to_string().contains("3.00 USD"), "{e}");
    // Equal to what is spent is allowed (and blocks further work).
    let ok = f
        .gate
        .set_cap(f.company_scope(), Period::Monthly, dollars(3), &f.owner)
        .await;
    assert!(ok.is_ok());
    // Token caps follow the same rule.
    let e = f
        .gate
        .set_cap(
            f.alice_scope(),
            Period::Monthly,
            Limit::Tokens { tokens: 149 },
            &f.owner,
        )
        .await
        .unwrap_err();
    assert!(matches!(e, BudgetError::CapBelowSpend { .. }), "{e}");
}

#[tokio::test]
async fn only_the_recorded_currency_can_be_capped() {
    let f = Fixture::new().await;
    let eur = Limit::Money {
        amount: Money::new(1000, Currency::new("EUR").unwrap()).unwrap(),
    };
    let e = f
        .gate
        .set_cap(f.company_scope(), Period::Monthly, eur, &f.owner)
        .await
        .unwrap_err();
    assert!(matches!(e, BudgetError::UnsupportedCurrency { .. }), "{e}");
    assert_eq!(f.count("budget_caps").await, 0);
}

#[tokio::test]
async fn setting_a_cap_replaces_it_and_returns_audit_data() {
    let f = Fixture::new().await;
    let first = f
        .gate
        .set_cap(f.company_scope(), Period::Monthly, dollars(10), &f.owner)
        .await
        .unwrap();
    assert!(first.previous.is_none());
    assert_eq!(first.audit.action, "budget.cap.set");
    assert_eq!(first.audit.actor_id, f.owner_id().as_str());
    let second = f
        .gate
        .set_cap(f.company_scope(), Period::Monthly, dollars(20), &f.owner)
        .await
        .unwrap();
    assert_eq!(second.previous.unwrap().limit, dollars(10));
    assert_eq!(second.cap.id, first.cap.id);
    f.gate
        .set_cap(
            f.alice_scope(),
            Period::Daily,
            Limit::Tokens { tokens: 5 },
            &f.owner,
        )
        .await
        .unwrap();
    let caps = f.gate.caps(f.company).await.unwrap();
    assert_eq!(caps.len(), 2);
    assert_eq!(caps[0].scope, f.company_scope());
    assert_eq!(caps[1].scope, f.alice_scope());

    let removed = f
        .gate
        .remove_cap(f.alice_scope(), Period::Daily, Metric::Tokens, &f.owner)
        .await
        .unwrap();
    assert_eq!(removed.audit.action, "budget.cap.remove");
    let e = f
        .gate
        .remove_cap(f.alice_scope(), Period::Daily, Metric::Tokens, &f.owner)
        .await
        .unwrap_err();
    assert!(matches!(e, BudgetError::NotFound { .. }), "{e}");
    let e = f
        .gate
        .set_cap(
            Scope::employee(f.company, f.outsider),
            Period::Daily,
            dollars(1),
            &f.owner,
        )
        .await
        .unwrap_err();
    assert!(matches!(e, BudgetError::Invalid(_)), "{e}");
}

#[tokio::test]
async fn raise_and_resume_needs_more_than_is_used_then_lets_work_continue() {
    let f = Fixture::new().await;
    let id = stopped(&f).await;
    let e = f
        .gate
        .resolve_incident(
            id,
            Resolution::RaiseAndResume {
                new_limit: dollars(10),
            },
            &f.owner,
            None,
        )
        .await
        .unwrap_err();
    assert!(matches!(e, BudgetError::RaiseDoesNotResume { .. }), "{e}");
    let e = f
        .gate
        .resolve_incident(
            id,
            Resolution::RaiseAndResume {
                new_limit: Limit::Tokens { tokens: 1 << 40 },
            },
            &f.owner,
            None,
        )
        .await
        .unwrap_err();
    assert!(matches!(e, BudgetError::Invalid(_)), "{e}");

    let r = f
        .gate
        .resolve_incident(
            id,
            Resolution::RaiseAndResume {
                new_limit: dollars(15),
            },
            &f.owner,
            Some("launch week".into()),
        )
        .await
        .unwrap();
    assert_eq!(r.incident.resolution, Some(ResolutionKind::RaiseAndResume));
    assert_eq!(
        r.incident.resolved_by.as_deref(),
        Some(f.owner_id().as_str())
    );
    assert_eq!(r.incident.new_cap_amount, Some(1500));
    assert_eq!(r.raised_cap.unwrap().limit, dollars(15));
    assert_eq!(r.audit.action, "budget.incident.resolve");
    assert_eq!(r.audit.resource_id, id.to_string());
    assert_eq!(r.audit.details["note"], "launch week");
    assert_eq!(r.audit.details["used_units_now"], 10_000_000);

    let d = f
        .gate
        .check(f.company, Some(f.alice), Origin::Unattended, FREE)
        .await
        .unwrap();
    assert!(
        matches!(d, Decision::Warn { pct: 66, .. }) || matches!(d, Decision::Allow),
        "{d:?}"
    );

    let e = f
        .gate
        .resolve_incident(id, Resolution::KeepPaused, &f.owner, None)
        .await
        .unwrap_err();
    assert!(matches!(e, BudgetError::Conflict(_)), "{e}");

    // Hitting the raised cap opens a new incident instead of reusing the old one.
    f.spend(f.bob, 5.0).await;
    let d = f
        .gate
        .check(f.company, Some(f.alice), Origin::Unattended, FREE)
        .await
        .unwrap();
    let Decision::Block { incidents, .. } = d else {
        panic!("{d:?}")
    };
    assert!(incidents[0].newly_opened);
    assert_ne!(incidents[0].id, id);
}

#[tokio::test]
async fn keep_paused_leaves_work_stopped_and_closes_the_incident() {
    let f = Fixture::new().await;
    let id = stopped(&f).await;
    let e = f
        .gate
        .resolve_incident(id, Resolution::Dismiss, &f.owner, None)
        .await
        .unwrap_err();
    assert!(
        matches!(e, BudgetError::Invalid(_)),
        "a stop cannot be dismissed: {e}"
    );
    let r = f
        .gate
        .resolve_incident(id, Resolution::KeepPaused, &f.owner, None)
        .await
        .unwrap();
    assert_eq!(r.incident.resolution, Some(ResolutionKind::KeepPaused));
    assert!(r.raised_cap.is_none());
    assert!(f.gate.incidents(f.company, true).await.unwrap().is_empty());
    assert_eq!(f.gate.incidents(f.company, false).await.unwrap().len(), 1);
    let d = f
        .gate
        .check(f.company, Some(f.alice), Origin::Unattended, FREE)
        .await
        .unwrap();
    let Decision::Block { incidents, .. } = d else {
        panic!("{d:?}")
    };
    assert_eq!(incidents[0].id, id);
    assert!(
        !incidents[0].newly_opened,
        "no second notification this period"
    );
}

#[tokio::test]
async fn warnings_can_be_dismissed_but_not_kept_paused() {
    let f = Fixture::new().await;
    f.cap(f.company_scope(), Period::Monthly, dollars(10)).await;
    f.spend(f.alice, 9.0).await;
    let Decision::Warn { incidents, .. } = f
        .gate
        .check(f.company, None, Origin::Unattended, FREE)
        .await
        .unwrap()
    else {
        panic!()
    };
    let id = incidents[0].id;
    let e = f
        .gate
        .resolve_incident(id, Resolution::KeepPaused, &f.owner, None)
        .await
        .unwrap_err();
    assert!(matches!(e, BudgetError::Invalid(_)), "{e}");
    let r = f
        .gate
        .resolve_incident(id, Resolution::Dismiss, &f.owner, None)
        .await
        .unwrap();
    assert_eq!(r.incident.kind, IncidentKind::Warning);
    assert_eq!(r.incident.resolution, Some(ResolutionKind::Dismissed));
    assert_eq!(r.audit.summary, "Dismissed the budget warning");
}

#[tokio::test]
async fn unpriced_incidents_explain_how_to_unblock() {
    let f = Fixture::new().await;
    f.cap(f.company_scope(), Period::Monthly, dollars(10)).await;
    let d = f
        .gate
        .check(
            f.company,
            None,
            Origin::Unattended,
            Estimate {
                cost_micros: None,
                tokens: 1,
            },
        )
        .await
        .unwrap();
    let Decision::Block { incidents, .. } = d else {
        panic!("{d:?}")
    };
    let id = incidents[0].id;
    let e = f
        .gate
        .resolve_incident(
            id,
            Resolution::RaiseAndResume {
                new_limit: dollars(20),
            },
            &f.owner,
            None,
        )
        .await
        .unwrap_err();
    assert!(e.to_string().contains("allow unpriced usage"), "{e}");
    let r = f
        .gate
        .resolve_incident(id, Resolution::KeepPaused, &f.owner, None)
        .await
        .unwrap();
    assert_eq!(r.incident.kind, IncidentKind::Unpriced);
}

#[tokio::test]
async fn unknown_incidents_are_not_found_and_deleting_a_company_removes_its_budget() {
    let f = Fixture::new().await;
    let e = f
        .gate
        .resolve_incident(IncidentId::new(), Resolution::KeepPaused, &f.owner, None)
        .await
        .unwrap_err();
    assert!(matches!(e, BudgetError::NotFound { .. }), "{e}");
    stopped(&f).await;
    sqlx::query("DELETE FROM companies WHERE id = ?")
        .bind(f.company.to_string())
        .execute(f.db.pool())
        .await
        .unwrap();
    assert_eq!(f.count("budget_caps").await, 0);
    assert_eq!(f.count("budget_incidents").await, 0);
}
