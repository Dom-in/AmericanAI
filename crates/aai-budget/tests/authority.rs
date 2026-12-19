//! Who may change a budget: only verified people; loosening is owner only.

mod common;

use aai_budget::{BudgetError, Decision, Estimate, Metric, Origin, Period, Resolution};
use aai_core::id::EmployeeId;
use aai_security::{Actor, CompanyScope, Role};
use common::{Fixture, dollars};

const FREE: Estimate = Estimate {
    cost_micros: Some(0),
    tokens: 0,
};

fn denied<T: std::fmt::Debug>(r: Result<T, BudgetError>) {
    match r {
        Err(BudgetError::PermissionDenied(_)) => {}
        other => panic!("expected permission denied, got {other:?}"),
    }
}

#[tokio::test]
async fn employees_and_the_system_cannot_change_budgets() {
    let f = Fixture::new().await;
    f.cap(f.company_scope(), Period::Monthly, dollars(10)).await;
    f.spend(f.alice, 10.0).await;
    let Decision::Block { incidents, .. } = f
        .gate
        .check(f.company, Some(f.alice), Origin::Unattended, FREE)
        .await
        .unwrap()
    else {
        panic!()
    };
    let id = incidents[0].id;
    for actor in [
        Actor::System,
        Actor::Employee(EmployeeId::new()),
        Actor::Employee(f.alice),
    ] {
        denied(
            f.gate
                .set_cap(f.company_scope(), Period::Monthly, dollars(100), &actor)
                .await,
        );
        denied(
            f.gate
                .set_cap(f.alice_scope(), Period::Daily, dollars(1), &actor)
                .await,
        );
        denied(
            f.gate
                .remove_cap(f.company_scope(), Period::Monthly, Metric::Money, &actor)
                .await,
        );
        denied(f.gate.set_allow_unpriced(f.company, true, &actor).await);
        denied(
            f.gate
                .resolve_incident(
                    id,
                    Resolution::RaiseAndResume {
                        new_limit: dollars(100),
                    },
                    &actor,
                    None,
                )
                .await,
        );
        denied(
            f.gate
                .resolve_incident(id, Resolution::KeepPaused, &actor, None)
                .await,
        );
    }
    // Nothing changed.
    assert!(f.gate.incident(id).await.unwrap().is_open());
    assert_eq!(f.gate.caps(f.company).await.unwrap()[0].limit, dollars(10));
    assert!(!f.gate.allow_unpriced(f.company).await.unwrap());
}

#[tokio::test]
async fn a_manager_can_tighten_but_only_the_owner_can_loosen() {
    let (f, authority) = Fixture::locked().await;
    let manager = f
        .person(
            &authority,
            "Mia",
            Role::Manager,
            CompanyScope::only([f.company]),
        )
        .await;
    let admin = f
        .person(&authority, "Ada", Role::Admin, CompanyScope::All)
        .await;

    // Tightening: a new cap, a lower cap, blocking unpriced usage.
    let set = f
        .gate
        .set_cap(f.company_scope(), Period::Monthly, dollars(10), &manager)
        .await
        .unwrap();
    assert_eq!(
        set.audit.actor_id,
        manager.human().unwrap().user_id().to_string()
    );
    assert_eq!(
        set.audit.actor_session_id,
        manager.human().unwrap().session_id().to_string()
    );
    f.gate
        .set_cap(f.company_scope(), Period::Monthly, dollars(8), &manager)
        .await
        .unwrap();
    f.gate
        .set_allow_unpriced(f.company, false, &manager)
        .await
        .unwrap();

    // Loosening: refused for a manager and an admin alike.
    for person in [&manager, &admin] {
        denied(
            f.gate
                .set_cap(f.company_scope(), Period::Monthly, dollars(9), person)
                .await,
        );
        denied(
            f.gate
                .remove_cap(f.company_scope(), Period::Monthly, Metric::Money, person)
                .await,
        );
        denied(f.gate.set_allow_unpriced(f.company, true, person).await);
    }

    f.spend(f.alice, 8.0).await;
    let Decision::Block { incidents, .. } = f
        .gate
        .check(f.company, Some(f.alice), Origin::Unattended, FREE)
        .await
        .unwrap()
    else {
        panic!()
    };
    let id = incidents[0].id;
    // A manager cannot accept a budget raise.
    denied(
        f.gate
            .resolve_incident(
                id,
                Resolution::RaiseAndResume {
                    new_limit: dollars(20),
                },
                &manager,
                None,
            )
            .await,
    );
    assert!(f.gate.incident(id).await.unwrap().is_open());
    // The owner can.
    let r = f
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
        .unwrap();
    assert_eq!(r.incident.resolved_by, Some(f.owner_id()));
    assert_eq!(f.gate.caps(f.company).await.unwrap()[0].limit, dollars(20));
}

#[tokio::test]
async fn a_manager_can_keep_work_paused() {
    let (f, authority) = Fixture::locked().await;
    let manager = f
        .person(
            &authority,
            "Mia",
            Role::Manager,
            CompanyScope::only([f.company]),
        )
        .await;
    f.cap(f.company_scope(), Period::Monthly, dollars(1)).await;
    f.spend(f.alice, 1.0).await;
    let Decision::Block { incidents, .. } = f
        .gate
        .check(f.company, None, Origin::Unattended, FREE)
        .await
        .unwrap()
    else {
        panic!()
    };
    let r = f
        .gate
        .resolve_incident(incidents[0].id, Resolution::KeepPaused, &manager, None)
        .await
        .unwrap();
    assert_eq!(
        r.audit.actor_id,
        manager.human().unwrap().user_id().to_string()
    );
}

#[tokio::test]
async fn people_outside_the_company_cannot_touch_its_budget() {
    let (f, authority) = Fixture::locked().await;
    let other = f
        .person(
            &authority,
            "Oli",
            Role::Manager,
            CompanyScope::only([f.other_company]),
        )
        .await;
    denied(
        f.gate
            .set_cap(f.company_scope(), Period::Monthly, dollars(5), &other)
            .await,
    );
    f.gate
        .set_cap(
            aai_budget::Scope::company(f.other_company),
            Period::Monthly,
            dollars(5),
            &other,
        )
        .await
        .unwrap();
    let member = f
        .person(&authority, "Max", Role::Member, CompanyScope::All)
        .await;
    denied(
        f.gate
            .set_cap(f.company_scope(), Period::Monthly, dollars(5), &member)
            .await,
    );
    assert!(f.gate.caps(f.company).await.unwrap().is_empty());
}
