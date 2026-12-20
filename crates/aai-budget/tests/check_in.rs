//! Spend check-ins: a task asks once when it passes the owner's amount, and
//! makes no unattended model call until the owner says to keep going.

mod common;

use aai_budget::{
    BlockReason, BudgetError, CheckInAnswer, Decision, Estimate, Money, Origin, Period,
    ReserveRequest,
};
use aai_core::id::{EmployeeId, TaskId};
use aai_security::{Actor, CompanyScope, Role};
use chrono::Duration;
use common::{Fixture, Use, dollars, micros};

fn estimate() -> Estimate {
    Estimate::from_usd(Some(0.01), 100).unwrap()
}

async fn set(f: &Fixture, cents: Option<i64>) {
    let amount = cents.map(|c| Money::usd_cents(c).unwrap());
    f.gate
        .set_check_in_amount(f.company, amount, &f.owner)
        .await
        .unwrap();
}

async fn spend(f: &Fixture, task: TaskId, employee: EmployeeId, cost: Option<f64>) {
    f.usage(Use {
        // A month earlier: a check-in counts the task's whole life.
        at: "2026-02-10T09:00:00Z",
        employee: Some(employee),
        task: Some(task),
        cost,
        tokens: Some((100, 50)),
        success: true,
    })
    .await;
}

async fn check(f: &Fixture, origin: Origin) -> Decision {
    f.gate
        .check_task(f.company, Some(f.alice), Some(f.task), origin, estimate())
        .await
        .unwrap()
}

fn newly_asked(d: &Decision) -> bool {
    match d {
        Decision::Block {
            reason: BlockReason::SpendCheckIn { newly_asked, .. },
            resumes_at: None,
            ..
        } => *newly_asked,
        other => panic!("expected a check-in, got {other:?}"),
    }
}

#[tokio::test]
async fn off_until_the_owner_sets_an_amount() {
    let f = Fixture::new().await;
    spend(&f, f.task, f.alice, Some(500.0)).await;
    assert_eq!(f.gate.check_in_amount(f.company).await.unwrap(), None);
    assert_eq!(check(&f, Origin::Unattended).await, Decision::Allow);
    assert!(f.gate.check_ins(f.company).await.unwrap().is_empty());
}

#[tokio::test]
async fn asks_once_and_waits_until_told_to_keep_going() {
    let f = Fixture::new().await;
    set(&f, Some(500)).await;
    spend(&f, f.task, f.alice, Some(4.99)).await;
    assert_eq!(check(&f, Origin::Unattended).await, Decision::Allow);

    // Another employee's work on the same task counts too.
    spend(&f, f.task, f.bob, Some(0.13)).await;
    let first = check(&f, Origin::Unattended).await;
    assert!(newly_asked(&first));
    let Decision::Block { reason, .. } = &first else {
        unreachable!()
    };
    let text = reason.message();
    assert!(
        text.contains("5.12 USD") && text.contains("5.00 USD"),
        "{text}"
    );
    assert!(
        !newly_asked(&check(&f, Origin::Unattended).await),
        "still held, but the owner is told once"
    );

    let waiting = f.gate.check_ins(f.company).await.unwrap();
    assert_eq!(waiting.len(), 1);
    assert_eq!(waiting[0].task, f.task);
    assert_eq!(waiting[0].task_title, "Task");
    assert_eq!(waiting[0].amount_micros, micros(5.0));
    assert_eq!(waiting[0].spent_micros, micros(5.12));
    assert_eq!(waiting[0].answer, None);

    let done = f
        .gate
        .answer_check_in(f.task, CheckInAnswer::KeepGoing, &f.owner)
        .await
        .unwrap();
    assert_eq!(done.check_in.answered_by, Some(f.owner_id()));
    assert_eq!(done.audit.action, "budget.check_in.answer");
    assert_eq!(done.audit.resource_id, f.task.to_string());

    spend(&f, f.task, f.alice, Some(100.0)).await;
    assert_eq!(check(&f, Origin::Unattended).await, Decision::Allow);
    assert!(f.gate.check_ins(f.company).await.unwrap().is_empty());
    // Keep going is final: nothing can make the task ask again.
    let again = f
        .gate
        .answer_check_in(f.task, CheckInAnswer::KeepPaused, &f.owner)
        .await;
    assert!(matches!(again, Err(BudgetError::Conflict(_))), "{again:?}");
}

#[tokio::test]
async fn only_this_task_waits_and_the_owner_is_never_blocked() {
    let f = Fixture::new().await;
    set(&f, Some(100)).await;
    // Spend without a task, and of no task this call is for.
    f.spend(f.alice, 50.0).await;
    assert_eq!(check(&f, Origin::Unattended).await, Decision::Allow);

    spend(&f, f.task, f.alice, Some(1.0)).await;
    assert_eq!(check(&f, Origin::Owner).await, Decision::Allow);
    assert!(
        f.gate.check_ins(f.company).await.unwrap().is_empty(),
        "the owner's own call asks nothing"
    );
    assert!(newly_asked(&check(&f, Origin::Unattended).await));
    for task in [None, Some(TaskId::new())] {
        let d = f
            .gate
            .check_task(
                f.company,
                Some(f.alice),
                task,
                Origin::Unattended,
                estimate(),
            )
            .await
            .unwrap();
        assert_eq!(d, Decision::Allow);
    }
    assert!(f.gate.check_ins(f.other_company).await.unwrap().is_empty());
}

#[tokio::test]
async fn keep_paused_holds_until_keep_going() {
    let f = Fixture::new().await;
    set(&f, Some(100)).await;
    spend(&f, f.task, f.alice, Some(2.0)).await;
    newly_asked(&check(&f, Origin::Unattended).await);
    f.gate
        .answer_check_in(f.task, CheckInAnswer::KeepPaused, &f.owner)
        .await
        .unwrap();
    assert!(!newly_asked(&check(&f, Origin::Unattended).await));

    // The owner's explicit "no" outlives the setting.
    set(&f, None).await;
    assert!(!newly_asked(&check(&f, Origin::Unattended).await));
    assert_eq!(f.gate.check_ins(f.company).await.unwrap().len(), 1);

    f.gate
        .answer_check_in(f.task, CheckInAnswer::KeepGoing, &f.owner)
        .await
        .unwrap();
    assert_eq!(check(&f, Origin::Unattended).await, Decision::Allow);
}

#[tokio::test]
async fn a_higher_amount_withdraws_a_question_it_would_not_have_asked() {
    let f = Fixture::new().await;
    set(&f, Some(100)).await;
    spend(&f, f.task, f.alice, Some(2.0)).await;
    assert!(newly_asked(&check(&f, Origin::Unattended).await));

    set(&f, Some(200)).await; // 2.00 spent still reaches 2.00
    assert!(!newly_asked(&check(&f, Origin::Unattended).await));
    set(&f, Some(300)).await;
    assert_eq!(check(&f, Origin::Unattended).await, Decision::Allow);
    spend(&f, f.task, f.alice, Some(1.0)).await;
    assert!(newly_asked(&check(&f, Origin::Unattended).await));
    set(&f, None).await;
    assert_eq!(check(&f, Origin::Unattended).await, Decision::Allow);
}

#[tokio::test]
async fn unknown_costs_are_reported_and_never_filled_in() {
    let f = Fixture::new().await;
    set(&f, Some(100)).await;
    spend(&f, f.task, f.alice, None).await;
    assert_eq!(check(&f, Origin::Unattended).await, Decision::Allow);
    spend(&f, f.task, f.alice, Some(1.5)).await;
    let Decision::Block { reason, .. } = check(&f, Origin::Unattended).await else {
        panic!("expected a check-in");
    };
    assert!(reason.message().contains("at least 1.50 USD"), "{reason:?}");
    assert_eq!(
        f.gate.check_ins(f.company).await.unwrap()[0].unpriced_requests,
        1
    );
}

#[tokio::test]
async fn caps_still_apply_after_keep_going() {
    let f = Fixture::new().await;
    set(&f, Some(100)).await;
    f.cap(f.company_scope(), Period::Monthly, dollars(5)).await;
    spend(&f, f.task, f.alice, Some(1.0)).await;
    newly_asked(&check(&f, Origin::Unattended).await);
    f.gate
        .answer_check_in(f.task, CheckInAnswer::KeepGoing, &f.owner)
        .await
        .unwrap();
    f.spend(f.alice, 5.0).await;
    assert!(matches!(
        check(&f, Origin::Unattended).await,
        Decision::Block {
            reason: BlockReason::CapReached { .. },
            ..
        }
    ));
}

#[tokio::test]
async fn reservations_ask_too() {
    let f = Fixture::new().await;
    let request = || ReserveRequest {
        company: f.company,
        employee: Some(f.alice),
        task: Some(f.task),
        origin: Origin::Unattended,
        estimate: estimate(),
        ttl: Duration::hours(1),
    };
    let held = f
        .gate
        .reserve(request())
        .await
        .unwrap()
        .reservation
        .unwrap();
    set(&f, Some(100)).await;
    spend(&f, f.task, f.alice, Some(1.0)).await;
    assert!(newly_asked(
        &f.gate.check_within(held, estimate()).await.unwrap()
    ));
    let refused = f.gate.reserve(request()).await.unwrap();
    assert!(!newly_asked(&refused.decision));
    assert_eq!(refused.reservation, None);
}

#[tokio::test]
async fn finished_tasks_are_not_listed() {
    let f = Fixture::new().await;
    set(&f, Some(100)).await;
    spend(&f, f.task, f.alice, Some(1.0)).await;
    newly_asked(&check(&f, Origin::Unattended).await);
    sqlx::query("UPDATE tasks SET status = 'cancelled' WHERE id = ?")
        .bind(f.task.to_string())
        .execute(f.db.pool())
        .await
        .unwrap();
    assert!(f.gate.check_ins(f.company).await.unwrap().is_empty());
}

#[tokio::test]
async fn only_an_owner_lets_more_be_spent() {
    let (f, authority) = Fixture::locked().await;
    let manager = f
        .person(
            &authority,
            "Mia",
            Role::Manager,
            CompanyScope::only([f.company]),
        )
        .await;
    let usd = |c| Some(Money::usd_cents(c).unwrap());
    let denied = |r: Result<_, BudgetError>| matches!(r, Err(BudgetError::PermissionDenied(_)));

    // A manager may turn check-ins on and lower the amount, nothing looser.
    for cents in [500, 300] {
        f.gate
            .set_check_in_amount(f.company, usd(cents), &manager)
            .await
            .unwrap();
    }
    for looser in [usd(400), None] {
        let r = f
            .gate
            .set_check_in_amount(f.company, looser, &manager)
            .await;
        assert!(denied(r.map(|_| ())));
    }
    assert_eq!(
        f.gate.check_in_amount(f.company).await.unwrap(),
        Some(micros(3.0))
    );

    spend(&f, f.task, f.alice, Some(3.0)).await;
    newly_asked(&check(&f, Origin::Unattended).await);
    for actor in [Actor::System, Actor::Employee(f.alice), manager.clone()] {
        let r = f
            .gate
            .answer_check_in(f.task, CheckInAnswer::KeepGoing, &actor)
            .await;
        assert!(denied(r.map(|_| ())), "{:?}", actor.kind());
    }
    let outside = f
        .person(
            &authority,
            "Otto",
            Role::Manager,
            CompanyScope::only([f.other_company]),
        )
        .await;
    let r = f
        .gate
        .answer_check_in(f.task, CheckInAnswer::KeepPaused, &outside)
        .await;
    assert!(denied(r.map(|_| ())));
    f.gate
        .answer_check_in(f.task, CheckInAnswer::KeepPaused, &manager)
        .await
        .unwrap();
}

#[tokio::test]
async fn bad_amounts_and_unknown_tasks_are_refused() {
    let f = Fixture::new().await;
    let zero = f
        .gate
        .set_check_in_amount(f.company, Some(Money::usd_cents(0).unwrap()), &f.owner)
        .await;
    assert!(matches!(zero, Err(BudgetError::Invalid(_))));
    let none = f
        .gate
        .answer_check_in(f.task, CheckInAnswer::KeepGoing, &f.owner)
        .await;
    assert!(matches!(none, Err(BudgetError::NotFound { .. })));
}
