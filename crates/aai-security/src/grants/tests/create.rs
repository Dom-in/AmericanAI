//! Creating, revoking and listing grants; the company switch.

use super::{FOLDER, is_needs_human, setup};
use crate::actor::{Actor, ActorKind};
use crate::audit::AuditOutcome;
use crate::error::SecurityError;
use crate::grants::{
    ActionKind, ArgPattern, ArgScope, FieldPattern, GrantKind, Outcome, RUN_GRANT_MAX_HOURS,
};
use crate::roles::Role;
use aai_core::RiskLevel;
use aai_core::id::{DeviceId, EmployeeId};
use serde_json::json;
use std::collections::BTreeMap;

const DAY: u64 = 24 * 60 * 60;

#[tokio::test]
async fn a_person_creates_a_standing_grant_and_each_use_is_audited() {
    let g = setup().await;
    let grant =
        g.p.create_standing(&g.owner, &g.call(), ArgScope::Exact, None, "tests are safe")
            .await
            .unwrap();
    assert_eq!(grant.kind, GrantKind::Standing);
    assert_eq!(grant.expires_at, g.e.now() + chrono::Duration::days(30));
    assert!(grant.created_by.starts_with("user:"));

    let created = g.audit_rows("grant.create").await;
    assert_eq!(created.len(), 1);
    assert_eq!(created[0].outcome, AuditOutcome::Allowed);
    assert_eq!(created[0].actor.kind(), ActorKind::Human);
    assert_eq!(created[0].seq, grant.create_audit_seq);

    for n in 1..=2 {
        let o = g.eval(g.call()).await;
        assert_eq!(o, Outcome::Allowed { grant_id: grant.id });
        let uses = g.audit_rows("grant.use").await;
        assert_eq!(uses.len(), n);
        assert_eq!(uses[0].actor.kind(), ActorKind::Employee);
        assert_eq!(
            uses[0].resource_id.as_deref(),
            Some(grant.id.to_string().as_str())
        );
    }
    assert_eq!(g.p.get(grant.id).await.unwrap().use_count, 2);
    assert!(g.e.svc.audit().verify_chain().await.unwrap().ok);
}

#[tokio::test]
async fn ai_employees_the_system_and_devices_cannot_create_grants() {
    let g = setup().await;
    for actor in [
        Actor::Employee(g.employee), // the employee granting itself
        Actor::Employee(EmployeeId::new()),
        Actor::System,
        Actor::Device(DeviceId::new()),
    ] {
        let err =
            g.p.create_standing(&actor, &g.call(), ArgScope::Exact, None, "trust me")
                .await
                .unwrap_err();
        assert!(matches!(err, SecurityError::Denied(_)), "{err:?}");
        let err =
            g.p.allow_for_run(&actor, &g.call(), g.run, ArgScope::Exact, "trust me")
                .await
                .unwrap_err();
        assert!(matches!(err, SecurityError::Denied(_)), "{err:?}");
    }
    assert_eq!(g.grant_rows().await, 0);
    let rows = g.audit_rows("grant.create").await;
    assert_eq!(rows.len(), 8);
    assert!(rows.iter().all(|r| r.outcome == AuditOutcome::Denied));
    assert!(is_needs_human(&g.eval(g.call()).await));
}

#[tokio::test]
async fn a_member_may_allow_for_a_run_but_not_permanently() {
    let g = setup().await;
    let member = g.user("Mia", Role::Member).await;
    let err =
        g.p.create_standing(&member, &g.call(), ArgScope::Exact, None, "")
            .await
            .unwrap_err();
    assert!(matches!(err, SecurityError::Denied(_)), "{err:?}");
    let grant =
        g.p.allow_for_run(&member, &g.call(), g.run, ArgScope::Exact, "just this run")
            .await
            .unwrap();
    assert_eq!(grant.kind, GrantKind::Run);
    assert_eq!(
        grant.expires_at,
        g.e.now() + chrono::Duration::hours(RUN_GRANT_MAX_HOURS as i64)
    );
    // A member cannot approve high risk, so cannot grant it for a run either.
    let mut high = g.call();
    high.risk = RiskLevel::High;
    let err =
        g.p.allow_for_run(&member, &high, g.run, ArgScope::Exact, "")
            .await
            .unwrap_err();
    assert!(
        matches!(
            err,
            SecurityError::Denied(_) | SecurityError::RequiresApproval { .. }
        ),
        "{err:?}"
    );
}

#[tokio::test]
async fn expiry_defaults_to_30_days_is_capped_at_90_and_expired_grants_stop() {
    let g = setup().await;
    for bad in [0, 91, 365] {
        let err =
            g.p.create_standing(&g.owner, &g.call(), ArgScope::Exact, Some(bad), "")
                .await
                .unwrap_err();
        assert!(matches!(err, SecurityError::Invalid(_)), "{bad}: {err:?}");
    }
    let grant =
        g.p.create_standing(&g.owner, &g.call(), ArgScope::Exact, Some(90), "")
            .await
            .unwrap();
    assert_eq!(grant.expires_at, g.e.now() + chrono::Duration::days(90));
    g.e.clock.advance_secs(90 * DAY - 1);
    assert_eq!(
        g.eval(g.call()).await,
        Outcome::Allowed { grant_id: grant.id }
    );
    g.e.clock.advance_secs(1);
    assert!(is_needs_human(&g.eval(g.call()).await));
    // The owner's session has long expired; read the store directly.
    assert!(!g.p.get(grant.id).await.unwrap().is_active(g.e.now()));
}

#[tokio::test]
async fn destructive_and_critical_calls_never_get_a_grant() {
    let g = setup().await;
    let mut delete = g.call();
    delete.action = ActionKind::Delete;
    delete.arguments = json!({ "path": "target" });
    let mut critical = g.call();
    critical.risk = RiskLevel::Critical;
    let mut spend = g.call();
    spend.action = ActionKind::Spend;
    for call in [delete, critical, spend] {
        let err =
            g.p.create_standing(&g.owner, &call, ArgScope::Exact, None, "")
                .await
                .unwrap_err();
        assert!(matches!(err, SecurityError::Denied(_)), "{err:?}");
        let err =
            g.p.allow_for_run(&g.owner, &call, g.run, ArgScope::Exact, "")
                .await
                .unwrap_err();
        assert!(matches!(err, SecurityError::Denied(_)), "{err:?}");
        assert!(is_needs_human(&g.eval(call).await));
    }
    assert_eq!(g.grant_rows().await, 0);
}

fn read_call(g: &super::G, path: &str) -> crate::grants::CallScope {
    let mut c = g.call();
    c.tool = "fs.read".into();
    c.action = ActionKind::Read;
    c.risk = RiskLevel::Low;
    c.arguments = json!({ "path": path });
    c
}

fn under(folder: &str) -> ArgScope {
    let mut fields = BTreeMap::new();
    fields.insert(
        "path".to_string(),
        FieldPattern::PathUnder {
            folder: folder.into(),
        },
    );
    ArgScope::ReadPattern {
        pattern: ArgPattern { fields },
    }
}

#[tokio::test]
async fn argument_patterns_are_for_read_only_calls_and_stay_inside_their_folder() {
    let g = setup().await;
    // Not for a command.
    let err =
        g.p.create_standing(&g.owner, &g.call(), under("src"), None, "")
            .await
            .unwrap_err();
    assert!(matches!(err, SecurityError::Invalid(_)), "{err:?}");
    // Not outside the working folder.
    let err =
        g.p.create_standing(
            &g.owner,
            &read_call(&g, "src/a.rs"),
            under("../other"),
            None,
            "",
        )
        .await
        .unwrap_err();
    assert!(matches!(err, SecurityError::Invalid(_)), "{err:?}");

    let grant =
        g.p.create_standing(
            &g.owner,
            &read_call(&g, "src/lib.rs"),
            under("src"),
            None,
            "",
        )
        .await
        .unwrap();
    let allowed = Outcome::Allowed { grant_id: grant.id };
    assert_eq!(g.eval(read_call(&g, "src/main.rs")).await, allowed);
    assert_eq!(g.eval(read_call(&g, r"SRC\deep\x.rs")).await, allowed);
    let abs = format!(r"{FOLDER}\src\y.rs");
    assert_eq!(g.eval(read_call(&g, &abs)).await, allowed);
    for escape in [
        "src/../secrets.txt",
        "../other/src/a.rs",
        "srcx/a.rs",
        "C:/Windows/win.ini",
    ] {
        assert!(
            is_needs_human(&g.eval(read_call(&g, escape)).await),
            "{escape}"
        );
    }
    // An extra argument, or a riskier read, does not match.
    let mut extra = read_call(&g, "src/a.rs");
    extra.arguments["follow_links"] = json!(true);
    assert!(is_needs_human(&g.eval(extra).await));
    let mut risky = read_call(&g, "src/a.rs");
    risky.risk = RiskLevel::Medium;
    assert!(is_needs_human(&g.eval(risky).await));
}

#[tokio::test]
async fn revoking_stops_a_grant_and_only_people_or_the_system_may_revoke() {
    let g = setup().await;
    let grant =
        g.p.create_standing(&g.owner, &g.call(), ArgScope::Exact, None, "")
            .await
            .unwrap();
    let err =
        g.p.revoke(&Actor::Employee(g.employee), grant.id, "I do not need it")
            .await
            .unwrap_err();
    assert!(matches!(err, SecurityError::Denied(_)));
    assert!(!is_needs_human(&g.eval(g.call()).await));

    let revoked =
        g.p.revoke(&g.owner, grant.id, "no longer needed")
            .await
            .unwrap();
    assert!(revoked.revoked_at.is_some());
    let active = g.p.list(&g.owner, g.company, None, false).await.unwrap();
    assert!(active.is_empty());
    let all = g.p.list(&g.owner, g.company, None, true).await.unwrap();
    assert_eq!(all.len(), 1);
    assert_eq!(all[0].revoke_reason.as_deref(), Some("no longer needed"));
    assert!(is_needs_human(&g.eval(g.call()).await));
    let err = g.p.revoke(&g.owner, grant.id, "again").await.unwrap_err();
    assert!(matches!(err, SecurityError::Conflict(_)));
    let outcomes: Vec<_> = g
        .audit_rows("grant.revoke")
        .await
        .into_iter()
        .map(|r| r.outcome)
        .collect();
    assert!(outcomes.contains(&AuditOutcome::Denied));
    assert_eq!(
        outcomes
            .iter()
            .filter(|o| **o == AuditOutcome::Allowed)
            .count(),
        2
    );
    assert!(outcomes.contains(&AuditOutcome::Failed));
}

#[tokio::test]
async fn grants_are_listed_per_company_and_employee() {
    let g = setup().await;
    let a =
        g.p.create_standing(&g.owner, &g.call(), ArgScope::Exact, None, "")
            .await
            .unwrap();
    let mut other = g.call();
    other.employee = EmployeeId::new();
    g.p.create_standing(&g.owner, &other, ArgScope::Exact, None, "")
        .await
        .unwrap();
    assert_eq!(
        g.p.list(&g.owner, g.company, None, false)
            .await
            .unwrap()
            .len(),
        2
    );
    let mine =
        g.p.list(&g.owner, g.company, Some(g.employee), false)
            .await
            .unwrap();
    assert_eq!(mine.len(), 1);
    assert_eq!(mine[0].id, a.id);
    let err =
        g.p.list(&Actor::Employee(g.employee), g.company, None, false)
            .await
            .unwrap_err();
    assert!(matches!(err, SecurityError::Denied(_)));
}

#[tokio::test]
async fn a_company_can_forbid_standing_grants() {
    let g = setup().await;
    let standing =
        g.p.create_standing(&g.owner, &g.call(), ArgScope::Exact, None, "")
            .await
            .unwrap();
    // Agents cannot flip the switch either way.
    let err =
        g.p.set_forbid_standing(&Actor::Employee(g.employee), g.company, false, "")
            .await
            .unwrap_err();
    assert!(matches!(err, SecurityError::Denied(_)));

    let revoked =
        g.p.set_forbid_standing(&g.owner, g.company, true, "no permanent permissions here")
            .await
            .unwrap();
    assert_eq!(revoked, vec![standing.id]);
    assert!(g.p.forbids_standing(g.company).await.unwrap());
    assert!(is_needs_human(&g.eval(g.call()).await));
    let err =
        g.p.create_standing(&g.owner, &g.call(), ArgScope::Exact, None, "")
            .await
            .unwrap_err();
    assert!(matches!(err, SecurityError::Denied(_)));
    // Run grants are still possible.
    let run =
        g.p.allow_for_run(&g.owner, &g.call(), g.run, ArgScope::Exact, "")
            .await
            .unwrap();
    assert_eq!(
        g.eval(g.call()).await,
        Outcome::Allowed { grant_id: run.id }
    );
    // A manager may not lift the ban (needs grant_permissions).
    let manager = g.user("Max", Role::Manager).await;
    assert!(
        g.p.set_forbid_standing(&manager, g.company, false, "")
            .await
            .is_err()
    );
    let settings = g.audit_rows("grant.company_setting").await;
    assert!(settings.iter().any(|r| r.outcome == AuditOutcome::Allowed));
    assert!(g.audit_rows("grant.revoke").await.len() == 1);
}
