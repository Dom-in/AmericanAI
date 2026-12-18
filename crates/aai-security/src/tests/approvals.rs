//! Human decisions on held actions, permission grants and the audit trail of
//! role changes.

use super::{Env, env};
use crate::actor::{Actor, ActorKind};
use crate::approvals::{ApproverRequirement, HeldAction, PermissionGrant, Verdict};
use crate::audit::{AuditOutcome, AuditQuery, AuditRecord};
use crate::error::SecurityError;
use crate::roles::{CompanyScope, Role};
use aai_core::RiskLevel;
use aai_core::id::{CompanyId, DeviceId, EmployeeId};
use serde_json::json;

fn held(company: CompanyId, risk: RiskLevel, requires: ApproverRequirement) -> HeldAction {
    HeldAction {
        kind: "tool_call".into(),
        id: uuid::Uuid::now_v7().to_string(),
        company: Some(company),
        risk,
        requires,
        requested_by: Some(EmployeeId::new()),
        summary: "Delete folder build/".into(),
    }
}

/// Newest audit row whose action matches `action` (exact or `prefix.`).
async fn last(e: &Env, action: &str) -> AuditRecord {
    e.svc
        .audit()
        .query(&AuditQuery {
            action: Some(action.into()),
            ..Default::default()
        })
        .await
        .unwrap()
        .entries
        .into_iter()
        .max_by_key(|r| r.seq)
        .unwrap_or_else(|| panic!("no audit row for {action}"))
}

#[tokio::test]
async fn a_human_with_the_right_role_decides_and_the_decision_is_audited() {
    let e = env().await;
    let (owner, session, _) = e.locked_owner().await;
    let o = session.actor();
    let company = CompanyId::new();
    let h = held(company, RiskLevel::High, ApproverRequirement::ByRisk);

    let d = e
        .svc
        .decide_approval(&o, &h, Verdict::Approve, Some("looks fine"))
        .await
        .unwrap();
    assert_eq!(d.verdict(), Verdict::Approve);
    assert_eq!(d.user_id(), owner.id);
    assert_eq!(d.decided_by(), format!("user:{}", owner.id));
    assert!(d.by_owner());
    assert_eq!(d.held_id(), h.id);

    let row = last(&e, "approval.approve_high").await;
    assert_eq!(row.seq, d.audit_seq());
    assert_eq!(row.outcome, AuditOutcome::Allowed);
    assert_eq!(row.actor.kind(), ActorKind::Human);
    assert_eq!(row.actor.id(), Some(owner.id.to_string().as_str()));
    assert_eq!(row.resource_kind, "approval");
    assert_eq!(row.resource_id.as_deref(), Some(h.id.as_str()));
    assert_eq!(row.company_id, Some(company.to_string()));
    assert_eq!(row.reason.as_deref(), Some("looks fine"));
    assert_eq!(row.details["before"], json!({ "status": "pending" }));
    assert_eq!(row.details["after"], json!({ "status": "approved" }));
    assert_eq!(row.details["held_kind"], "tool_call");
    assert_eq!(
        row.details["requested_by"],
        json!(h.requested_by.unwrap().to_string())
    );

    // Deny is audited the same way.
    let h2 = held(company, RiskLevel::Low, ApproverRequirement::ByRisk);
    let d2 = e
        .svc
        .decide_approval(&o, &h2, Verdict::Deny, None)
        .await
        .unwrap();
    let row = last(&e, "approval.reject").await;
    assert_eq!(row.seq, d2.audit_seq());
    assert_eq!(row.resource_id.as_deref(), Some(h2.id.as_str()));
    assert_eq!(row.details["after"], json!({ "status": "rejected" }));

    // A decision that could not be applied leaves a failed entry.
    let rec = e
        .svc
        .record_approval_not_applied(d2, "already decided")
        .await
        .unwrap();
    assert_eq!(rec.outcome, AuditOutcome::Failed);
    assert_eq!(rec.action, "approval.apply");
    assert_eq!(rec.actor.id(), Some(owner.id.to_string().as_str()));
    assert_eq!(rec.resource_id.as_deref(), Some(h2.id.as_str()));
}

#[tokio::test]
async fn ai_employees_and_other_non_humans_can_never_decide() {
    let e = env().await;
    let company = CompanyId::new();
    for verdict in [Verdict::Approve, Verdict::Deny] {
        let mut h = held(company, RiskLevel::Low, ApproverRequirement::ByRisk);
        let requester = h.requested_by.unwrap();
        // Its own held action, another employee's, and no employee at all.
        for actor in [
            Actor::Employee(requester),
            Actor::Employee(EmployeeId::new()),
            Actor::System,
            Actor::Device(DeviceId::new()),
        ] {
            h.id = uuid::Uuid::now_v7().to_string();
            let err = e
                .svc
                .decide_approval(&actor, &h, verdict, Some("approved by the agent"))
                .await
                .unwrap_err();
            assert!(matches!(err, SecurityError::Denied(_)), "{actor:?}: {err}");
            let action = match verdict {
                Verdict::Approve => "approval.approve_low",
                Verdict::Deny => "approval.reject",
            };
            let row = last(&e, action).await;
            assert_eq!(row.outcome, AuditOutcome::Denied);
            assert_eq!(row.actor.kind(), actor.kind());
            assert_eq!(row.resource_id.as_deref(), Some(h.id.as_str()));
        }
    }
}

#[tokio::test]
async fn owner_only_actions_need_an_owner_and_roles_are_enforced() {
    let e = env().await;
    let (_, session, _) = e.locked_owner().await;
    let o = session.actor();
    let company = CompanyId::new();
    let admin = e.add_user(&o, "Ada", Role::Admin, CompanyScope::All).await;
    let manager = e
        .add_user(&o, "Mona", Role::Manager, CompanyScope::only([company]))
        .await;
    let member = e.add_user(&o, "Mel", Role::Member, CompanyScope::All).await;
    let viewer = e.add_user(&o, "Vic", Role::Viewer, CompanyScope::All).await;
    let a = e.login(&admin).await.0.actor();
    let mgr = e.login(&manager).await.0.actor();
    let mem = e.login(&member).await.0.actor();
    let view = e.login(&viewer).await.0.actor();

    // Owner-only: an admin may not approve, but may refuse.
    let owner_only = held(company, RiskLevel::Medium, ApproverRequirement::Owner);
    let err = e
        .svc
        .decide_approval(&a, &owner_only, Verdict::Approve, None)
        .await
        .unwrap_err();
    assert!(
        matches!(
            err,
            SecurityError::RequiresApproval {
                by: Role::Owner,
                ..
            }
        ),
        "{err}"
    );
    let row = last(&e, "approval.approve_medium").await;
    assert_eq!(row.outcome, AuditOutcome::Denied);
    assert_eq!(row.actor.id(), Some(admin.id.to_string().as_str()));
    let d = e
        .svc
        .decide_approval(&a, &owner_only, Verdict::Deny, None)
        .await
        .unwrap();
    assert!(!d.by_owner());
    // The owner may approve it.
    let owner_only2 = held(company, RiskLevel::Medium, ApproverRequirement::Owner);
    assert!(
        e.svc
            .decide_approval(&o, &owner_only2, Verdict::Approve, None)
            .await
            .unwrap()
            .by_owner()
    );

    // By risk: a member may not approve high risk, a manager may (in scope).
    let high = held(company, RiskLevel::High, ApproverRequirement::ByRisk);
    assert!(
        e.svc
            .decide_approval(&mem, &high, Verdict::Approve, None)
            .await
            .is_err()
    );
    assert_eq!(
        last(&e, "approval.approve_high").await.outcome,
        AuditOutcome::Denied
    );
    e.svc
        .decide_approval(&mgr, &high, Verdict::Approve, None)
        .await
        .unwrap();
    // ... but not outside the companies they are limited to.
    let elsewhere = held(
        CompanyId::new(),
        RiskLevel::Low,
        ApproverRequirement::ByRisk,
    );
    assert!(matches!(
        e.svc
            .decide_approval(&mgr, &elsewhere, Verdict::Approve, None)
            .await
            .unwrap_err(),
        SecurityError::Denied(_)
    ));
    // Critical needs an admin; a viewer decides nothing.
    let critical = held(company, RiskLevel::Critical, ApproverRequirement::ByRisk);
    assert!(
        e.svc
            .decide_approval(&mgr, &critical, Verdict::Approve, None)
            .await
            .is_err()
    );
    e.svc
        .decide_approval(&a, &critical, Verdict::Approve, None)
        .await
        .unwrap();
    for v in [Verdict::Approve, Verdict::Deny] {
        let low = held(company, RiskLevel::Low, ApproverRequirement::ByRisk);
        assert!(e.svc.decide_approval(&view, &low, v, None).await.is_err());
    }

    // A revoked session stops deciding.
    e.svc.revoke_user_sessions(&o, member.id).await.unwrap();
    let low = held(company, RiskLevel::Low, ApproverRequirement::ByRisk);
    assert!(
        e.svc
            .decide_approval(&mem, &low, Verdict::Approve, None)
            .await
            .is_err()
    );

    // Malformed targets are refused before anything else.
    let mut bad = held(company, RiskLevel::Low, ApproverRequirement::ByRisk);
    bad.id = " ".into();
    assert!(matches!(
        e.svc
            .decide_approval(&o, &bad, Verdict::Approve, None)
            .await
            .unwrap_err(),
        SecurityError::Invalid(_)
    ));
}

#[tokio::test]
async fn permission_grants_are_human_only_and_audited_with_before_and_after() {
    let e = env().await;
    let (owner, session, _) = e.locked_owner().await;
    let o = session.actor();
    let company = CompanyId::new();
    let employee = EmployeeId::new();
    let grant = PermissionGrant {
        company,
        employee,
        before: json!({ "allowed_tools": ["fs.read"] }),
        after: json!({ "allowed_tools": ["fs.read", "fs.write"] }),
        reason: "needs to write reports".into(),
    };

    let rec = e.svc.authorize_permission_grant(&o, &grant).await.unwrap();
    assert_eq!(rec.action, "employee.grant_permissions");
    assert_eq!(rec.outcome, AuditOutcome::Allowed);
    assert_eq!(rec.actor.id(), Some(owner.id.to_string().as_str()));
    assert_eq!(rec.resource_kind, "employee");
    assert_eq!(rec.resource_id, Some(employee.to_string()));
    assert_eq!(rec.company_id, Some(company.to_string()));
    assert_eq!(rec.details["before"], grant.before);
    assert_eq!(rec.details["after"], grant.after);
    assert_eq!(rec.reason.as_deref(), Some("needs to write reports"));

    // The employee itself, another employee and the system cannot grant.
    for actor in [
        Actor::Employee(employee),
        Actor::Employee(EmployeeId::new()),
        Actor::System,
    ] {
        let err = e
            .svc
            .authorize_permission_grant(&actor, &grant)
            .await
            .unwrap_err();
        assert!(matches!(err, SecurityError::Denied(_)), "{actor:?}: {err}");
        let row = last(&e, "employee.grant_permissions").await;
        assert_eq!(row.outcome, AuditOutcome::Denied);
        assert_eq!(row.actor.kind(), actor.kind());
        assert_eq!(row.resource_id, Some(employee.to_string()));
    }

    // A manager needs an admin.
    let manager = e
        .add_user(&o, "Mona", Role::Manager, CompanyScope::only([company]))
        .await;
    let m = e.login(&manager).await.0.actor();
    assert!(matches!(
        e.svc
            .authorize_permission_grant(&m, &grant)
            .await
            .unwrap_err(),
        SecurityError::RequiresApproval {
            by: Role::Admin,
            ..
        }
    ));

    // A grant that changes nothing is refused.
    let noop = PermissionGrant {
        after: grant.before.clone(),
        ..grant.clone()
    };
    assert!(matches!(
        e.svc
            .authorize_permission_grant(&o, &noop)
            .await
            .unwrap_err(),
        SecurityError::Invalid(_)
    ));
}

#[tokio::test]
async fn role_changes_are_audited_with_actor_target_before_and_after() {
    let e = env().await;
    let (owner, session, _) = e.locked_owner().await;
    let o = session.actor();
    let member = e.add_user(&o, "Mel", Role::Member, CompanyScope::All).await;

    e.svc
        .set_user_role(&o, member.id, Role::Admin, CompanyScope::All)
        .await
        .unwrap();
    let row = last(&e, "user.manage").await;
    assert_eq!(row.outcome, AuditOutcome::Allowed);
    assert_eq!(row.actor.id(), Some(owner.id.to_string().as_str()));
    assert_eq!(row.resource_kind, "user");
    assert_eq!(row.resource_id, Some(member.id.to_string()));
    assert_eq!(row.details["change"], "role");
    assert_eq!(row.details["old"]["role"], "member");
    assert_eq!(row.details["new"]["role"], "admin");

    // A refused change (an admin may not promote anyone to owner, itself
    // included) is on record too.
    let admin = e.login(&e.svc.get_user(&o, member.id).await.unwrap()).await;
    let a = admin.0.actor();
    assert!(
        e.svc
            .set_user_role(&a, member.id, Role::Owner, CompanyScope::All)
            .await
            .is_err()
    );
    let row = last(&e, "user.manage").await;
    assert_eq!(row.outcome, AuditOutcome::Denied);
    assert_eq!(row.actor.id(), Some(member.id.to_string().as_str()));
    // And an AI employee cannot change roles at all.
    assert!(
        e.svc
            .set_user_role(
                &Actor::Employee(EmployeeId::new()),
                member.id,
                Role::Owner,
                CompanyScope::All
            )
            .await
            .is_err()
    );
    let row = last(&e, "user.manage").await;
    assert_eq!(row.outcome, AuditOutcome::Denied);
    assert_eq!(row.actor.kind(), ActorKind::Employee);
}
