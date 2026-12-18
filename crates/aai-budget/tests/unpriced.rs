//! Unpriced usage, scope validation and the status view.

mod common;

use aai_budget::{
    BlockReason, BudgetError, Decision, Estimate, IncidentKind, Limit, Origin, Period,
};
use common::{Fixture, Use, dollars};

const FREE: Estimate = Estimate {
    cost_micros: Some(0),
    tokens: 0,
};

#[tokio::test]
async fn unpriced_usage_blocks_by_default_and_can_be_allowed() {
    let f = Fixture::new().await;
    f.cap(f.company_scope(), Period::Monthly, dollars(10)).await;
    // A failed request without a cost is not unpriced usage.
    f.usage(Use {
        at: "2026-03-03T00:00:00Z",
        employee: Some(f.alice),
        task: None,
        cost: None,
        tokens: None,
        success: false,
    })
    .await;
    assert_eq!(
        f.gate
            .check(f.company, Some(f.alice), Origin::Unattended, FREE)
            .await
            .unwrap(),
        Decision::Allow
    );

    // An unknown price on the next call blocks.
    let d = f
        .gate
        .check(
            f.company,
            Some(f.alice),
            Origin::Unattended,
            Estimate::from_usd(None, 10).unwrap(),
        )
        .await
        .unwrap();
    let Decision::Block {
        reason,
        resumes_at,
        incidents,
    } = d
    else {
        panic!("{d:?}")
    };
    assert!(matches!(reason, BlockReason::UnpricedUsage { .. }));
    assert_eq!(
        resumes_at, None,
        "only the owner can unblock unpriced usage"
    );
    assert_eq!(
        f.gate.incident(incidents[0].id).await.unwrap().kind,
        IncidentKind::Unpriced
    );

    // So does a recorded request whose cost is unknown.
    f.usage(Use {
        at: "2026-03-04T00:00:00Z",
        employee: Some(f.bob),
        task: None,
        cost: None,
        tokens: Some((5, 5)),
        success: true,
    })
    .await;
    assert!(
        f.gate
            .check(f.company, Some(f.alice), Origin::Unattended, FREE)
            .await
            .unwrap()
            .is_blocked()
    );
    // The owner is still only warned.
    assert!(matches!(
        f.gate
            .check(f.company, None, Origin::Owner, FREE)
            .await
            .unwrap(),
        Decision::Warn {
            owner_exempt: true,
            ..
        }
    ));

    assert!(!f.gate.allow_unpriced(f.company).await.unwrap());
    let audit = f
        .gate
        .set_allow_unpriced(f.company, true, &f.owner)
        .await
        .unwrap();
    assert_eq!(audit.action, "budget.unpriced.set");
    assert!(f.gate.allow_unpriced(f.company).await.unwrap());
    assert_eq!(
        f.gate
            .check(f.company, Some(f.alice), Origin::Unattended, FREE)
            .await
            .unwrap(),
        Decision::Allow
    );
}

#[tokio::test]
async fn unpriced_usage_does_not_matter_without_a_money_cap() {
    let f = Fixture::new().await;
    f.cap(
        f.company_scope(),
        Period::Monthly,
        Limit::Tokens { tokens: 1_000_000 },
    )
    .await;
    let d = f
        .gate
        .check(
            f.company,
            None,
            Origin::Unattended,
            Estimate {
                cost_micros: None,
                tokens: 10,
            },
        )
        .await
        .unwrap();
    assert_eq!(d, Decision::Allow);
}

#[tokio::test]
async fn scopes_are_validated() {
    let f = Fixture::new().await;
    let e = f
        .gate
        .check(f.company, Some(f.outsider), Origin::Unattended, FREE)
        .await
        .unwrap_err();
    assert!(matches!(e, BudgetError::Invalid(_)), "{e}");
    let e = f
        .gate
        .check(
            aai_core::id::CompanyId::new(),
            None,
            Origin::Unattended,
            FREE,
        )
        .await
        .unwrap_err();
    assert!(
        matches!(
            e,
            BudgetError::NotFound {
                entity: "company",
                ..
            }
        ),
        "{e}"
    );
    let e = f
        .gate
        .check(
            f.company,
            Some(aai_core::id::EmployeeId::new()),
            Origin::Unattended,
            FREE,
        )
        .await
        .unwrap_err();
    assert!(
        matches!(
            e,
            BudgetError::NotFound {
                entity: "employee",
                ..
            }
        ),
        "{e}"
    );
    let bad = Estimate {
        cost_micros: Some(-1),
        tokens: 0,
    };
    assert!(matches!(
        f.gate.check(f.company, None, Origin::Unattended, bad).await,
        Err(BudgetError::Invalid(_))
    ));
}

#[tokio::test]
async fn status_reports_every_applicable_cap() {
    let f = Fixture::new().await;
    f.cap(f.company_scope(), Period::Monthly, dollars(10)).await;
    f.cap(
        f.alice_scope(),
        Period::Daily,
        Limit::Tokens { tokens: 500 },
    )
    .await;
    f.spend(f.alice, 2.5).await;
    let all = f.gate.status(f.company, Some(f.alice)).await.unwrap();
    assert_eq!(all.len(), 2);
    assert_eq!(all[0].recorded, 2_500_000);
    assert_eq!(all[0].cap_units, 10_000_000);
    assert_eq!(all[1].recorded, 0, "the spend was on the 10th, not today");
    let company_only = f.gate.status(f.company, None).await.unwrap();
    assert_eq!(company_only.len(), 1);
}
