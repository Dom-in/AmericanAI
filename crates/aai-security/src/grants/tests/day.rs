//! "Allow for 24 hours": who may give it, when it ends, and that neither a
//! restart nor a changed clock stretches it. All times come from a clock the
//! test controls.

use super::{G, is_needs_human, setup};
use crate::SecurityService;
use crate::actor::{Actor, ActorKind};
use crate::audit::AuditOutcome;
use crate::clock::ManualClock;
use crate::error::SecurityError;
use crate::grants::{
    ActionKind, ArgScope, CLOCK_SET_BACK, CallScope, Grant, GrantKind, GrantPolicy, Outcome,
};
use crate::roles::Role;
use crate::tests::{OWNER_PW, pw};
use aai_core::RiskLevel;
use aai_core::id::{DeviceId, EmployeeId, RunId};
use chrono::Duration;
use std::sync::Arc;

const HOUR: u64 = 60 * 60;

async fn day(g: &G) -> Grant {
    g.p.allow_for_day(&g.owner, &g.call(), ArgScope::Exact, "today only")
        .await
        .unwrap()
}

/// The same database after the application was closed and opened again.
fn restarted(g: &G) -> (GrantPolicy, ManualClock) {
    let clock = g.e.clock.restarted();
    let svc = SecurityService::for_tests(
        g.e.db.clone(),
        g.e.bus.clone(),
        g.e.keys.clone(),
        Arc::new(clock.clone()),
    );
    (GrantPolicy::new(svc), clock)
}

async fn asks(p: &GrantPolicy, g: &G, call: CallScope) -> bool {
    let looked = p.look(&g.req(call.clone())).await.unwrap();
    let decided = p.evaluate(&g.req(call)).await.unwrap();
    assert_eq!(looked, decided, "a look and the decision agree");
    is_needs_human(&decided)
}

#[tokio::test]
async fn it_covers_any_run_for_24_hours_and_the_end_is_in_the_audit_trail() {
    let g = setup().await;
    let grant = day(&g).await;
    assert_eq!(grant.kind, GrantKind::Day);
    assert_eq!(grant.expires_at, g.e.now() + Duration::hours(24));
    assert_eq!(g.p.get(grant.id).await.unwrap(), grant, "stored as made");

    let made = &g.audit_rows("grant.create").await[0];
    assert_eq!(made.actor.kind(), ActorKind::Human);
    assert_eq!(made.details["grant_kind"], "day");
    assert_eq!(
        made.details["expires_at"],
        serde_json::json!(grant.expires_at)
    );

    let mut other_run = g.req(g.call());
    other_run.run = RunId::new();
    assert_eq!(
        g.p.evaluate(&other_run).await.unwrap(),
        Outcome::Allowed { grant_id: grant.id }
    );
    g.p.end_run(&Actor::System, g.run).await.unwrap();
    let mut different = g.call();
    different.arguments = serde_json::json!({ "command": "cargo publish" });
    assert!(asks(&g.p, &g, different).await, "only this exact call");

    g.e.clock.advance_secs(24 * HOUR - 1);
    assert!(!asks(&g.p, &g, g.call()).await, "the last second");
    g.e.clock.advance_secs(1);
    assert!(asks(&g.p, &g, g.call()).await, "24 hours are over");
}

#[tokio::test]
async fn looking_uses_nothing_and_writes_nothing() {
    let g = setup().await;
    let grant = day(&g).await;
    for _ in 0..3 {
        assert_eq!(
            g.p.look(&g.req(g.call())).await.unwrap(),
            Outcome::Allowed { grant_id: grant.id }
        );
    }
    let mut hard = g.call();
    hard.arguments = serde_json::json!({ "command": "format c:" });
    assert!(matches!(
        g.p.look(&g.req(hard)).await.unwrap(),
        Outcome::Refused { .. }
    ));
    assert_eq!(g.p.get(grant.id).await.unwrap().use_count, 0);
    assert!(g.audit_rows("grant.use").await.is_empty());
    assert!(g.audit_rows("grant.hard_refused").await.is_empty());
}

#[tokio::test]
async fn it_ends_on_time_across_a_restart() {
    let g = setup().await;
    let grant = day(&g).await;
    g.e.clock.advance_secs(23 * HOUR);
    let (p, clock) = restarted(&g);
    assert_eq!(
        p.look(&g.req(g.call())).await.unwrap(),
        Outcome::Allowed { grant_id: grant.id }
    );
    clock.advance_secs(HOUR);
    assert!(asks(&p, &g, g.call()).await);
}

#[tokio::test]
async fn setting_the_clock_back_ends_it_at_once() {
    let g = setup().await;
    let start = g.e.now();
    let grant = day(&g).await;
    let standing = {
        let mut call = g.call();
        call.arguments = serde_json::json!({ "command": "cargo fmt" });
        g.p.create_standing(&g.owner, &call, ArgScope::Exact, None, "routine")
            .await
            .unwrap()
    };
    g.e.clock.advance_secs(10 * HOUR);
    // Nobody asked anything in these ten hours.
    g.e.clock.set_wall(start);
    assert!(asks(&g.p, &g, g.call()).await);

    let ended = g.p.get(grant.id).await.unwrap();
    assert_eq!(ended.revoke_reason.as_deref(), Some(CLOCK_SET_BACK));
    assert_eq!(ended.revoked_by.as_deref(), Some("system"));
    let rows = g.audit_rows("grant.revoke").await;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].reason.as_deref(), Some(CLOCK_SET_BACK));
    // Moving it forward again does not bring it back.
    g.e.clock.set_wall(start + Duration::hours(10));
    assert!(asks(&g.p, &g, g.call()).await);
    // A dated permission keeps its date.
    assert!(g.p.get(standing.id).await.unwrap().revoked_at.is_none());
    // And a new one can be given under the corrected clock.
    g.e.clock.set_wall(start + Duration::hours(10));
    // (The owner signs in again: after ten hours the session had ended.)
    let user = g.owner.human().unwrap().user_id();
    let (session, _) = g.e.authority.login(user, &pw(OWNER_PW)).await.unwrap();
    let again =
        g.p.allow_for_day(&session.actor(), &g.call(), ArgScope::Exact, "today")
            .await
            .unwrap();
    assert_eq!(
        g.eval(g.call()).await,
        Outcome::Allowed { grant_id: again.id }
    );
}

#[tokio::test]
async fn setting_the_clock_back_while_the_app_is_closed_ends_it() {
    let g = setup().await;
    let start = g.e.now();
    let grant = day(&g).await;
    g.e.clock.advance_secs(20 * HOUR);
    g.p.keep_time().await.unwrap();
    g.e.clock.set_wall(start + Duration::hours(1));
    let (p, _clock) = restarted(&g);
    assert!(asks(&p, &g, g.call()).await);
    assert!(p.get(grant.id).await.unwrap().revoked_at.is_some());
}

#[tokio::test]
async fn small_corrections_keep_it_but_add_no_time() {
    let g = setup().await;
    let grant = day(&g).await;
    // The clock is corrected by a minute, twenty times over the day.
    for _ in 0..20 {
        g.e.clock.advance_secs(HOUR);
        assert!(!asks(&g.p, &g, g.call()).await);
    }
    g.e.clock.set_wall(g.e.now() - Duration::seconds(60));
    assert!(!asks(&g.p, &g, g.call()).await);
    assert!(g.p.get(grant.id).await.unwrap().revoked_at.is_none());
    g.e.clock.advance_secs(4 * HOUR);
    assert!(
        g.e.now() < grant.expires_at,
        "the wall clock still says it is valid"
    );
    assert!(
        asks(&g.p, &g, g.call()).await,
        "but 24 hours have really passed"
    );
}

#[tokio::test]
async fn many_small_steps_back_are_noticed_together() {
    let g = setup().await;
    let grant = day(&g).await;
    for _ in 0..10 {
        g.e.clock.set_wall(g.e.now() - Duration::seconds(60));
        g.p.keep_time().await.unwrap();
    }
    assert!(g.p.get(grant.id).await.unwrap().revoked_at.is_some());
}

#[tokio::test]
async fn only_a_person_who_may_give_lasting_permissions_can_give_or_change_it() {
    let g = setup().await;
    let member = g.user("Mia", Role::Member).await;
    for actor in [
        Actor::Employee(g.employee),
        Actor::Employee(EmployeeId::new()),
        Actor::System,
        Actor::Device(DeviceId::new()),
        member,
    ] {
        let err =
            g.p.allow_for_day(&actor, &g.call(), ArgScope::Exact, "trust me")
                .await
                .unwrap_err();
        assert!(matches!(err, SecurityError::Denied(_)), "{err:?}");
    }
    assert_eq!(g.grant_rows().await, 0);

    let grant = day(&g).await;
    let own = Actor::Employee(g.employee);
    assert!(g.p.revoke(&own, grant.id, "x").await.is_err());
    assert_eq!(g.p.get(grant.id).await.unwrap(), grant, "unchanged");
    // Reaching for the tables with a command is on the never-allowed list.
    let mut sql = g.call();
    sql.arguments = serde_json::json!({
        "command": "sqlite3 x.db \"UPDATE security_grants SET expires_at = '2099'\""
    });
    assert!(matches!(g.eval(sql).await, Outcome::Refused { .. }));
    let mut clock = g.call();
    clock.arguments =
        serde_json::json!({ "command": "sqlite3 x.db \"DELETE FROM security_grant_clock\"" });
    assert!(matches!(g.eval(clock).await, Outcome::Refused { .. }));
}

#[tokio::test]
async fn deletions_critical_calls_and_companies_that_forbid_it_get_none() {
    let g = setup().await;
    let mut delete = g.call();
    delete.action = ActionKind::Delete;
    let mut critical = g.call();
    critical.risk = RiskLevel::Critical;
    for call in [delete, critical] {
        assert!(
            g.p.allow_for_day(&g.owner, &call, ArgScope::Exact, "")
                .await
                .is_err()
        );
    }
    let grant = day(&g).await;
    let ended =
        g.p.set_forbid_standing(&g.owner, g.company, true, "no exceptions")
            .await
            .unwrap();
    assert_eq!(ended, vec![grant.id], "switching it off takes it back");
    assert!(asks(&g.p, &g, g.call()).await);
    assert!(
        g.p.allow_for_day(&g.owner, &g.call(), ArgScope::Exact, "")
            .await
            .is_err()
    );
    let denied = g.audit_rows("grant.create").await;
    assert!(denied.iter().any(|r| r.outcome == AuditOutcome::Denied));
}
