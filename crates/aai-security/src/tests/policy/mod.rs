//! Security policy: who may change it, validation, versioning, audit.

mod changes;

use super::{OWNER_PW, env, pw};
use crate::actor::{Actor, ActorKind};
use crate::audit::{AuditOutcome, AuditQuery};
use crate::authz::Action;
use crate::error::SecurityError;
use crate::policy::{EgressDefault, LockoutPolicy, PackageInstallPolicy, SecurityPolicy};
use crate::roles::{CompanyScope, Role};
use aai_core::id::{DeviceId, EmployeeId};
use aai_core::{ApprovalPolicy, EventKind};
use serde_json::json;

#[test]
fn the_default_policy_is_valid_and_conservative() {
    let p = SecurityPolicy::default();
    p.validate().unwrap();
    assert_eq!(p.default_approval_policy, ApprovalPolicy::AskForHighRisk);
    assert_eq!(p.risk.critical.min_approver_role, Role::Admin);
    assert!(p.risk.critical.require_reauth);
    assert_eq!(p.risk.high.min_approver_role, Role::Manager);
    assert_eq!(p.package_install, PackageInstallPolicy::RequireApproval);
    assert_eq!(p.network_egress.default, EgressDefault::AskForUnlisted);
    // Round-trips through its JSON form.
    let json = serde_json::to_value(&p).unwrap();
    assert_eq!(serde_json::from_value::<SecurityPolicy>(json).unwrap(), p);
}

#[test]
fn unsafe_or_meaningless_settings_are_rejected() {
    let ok = SecurityPolicy::default;
    let mut cases: Vec<(&str, SecurityPolicy)> = Vec::new();
    let mut add = |name: &'static str, f: &dyn Fn(&mut SecurityPolicy)| {
        let mut p = ok();
        f(&mut p);
        cases.push((name, p));
    };
    add("idle too short", &|p| p.session.idle_timeout_secs = 10);
    add("idle too long", &|p| {
        p.session.idle_timeout_secs = 400 * 86400
    });
    add("absolute below idle", &|p| {
        p.session.absolute_timeout_secs = 60
    });
    add("reauth window zero", &|p| p.session.reauth_window_secs = 0);
    add("reauth window a day", &|p| {
        p.session.reauth_window_secs = 86400
    });
    add("lockout off", &|p| p.lockout.max_attempts = 1_000_000);
    add("lockout after one typo", &|p| p.lockout.max_attempts = 1);
    add("no lock time", &|p| p.lockout.base_lock_secs = 0);
    add("max below base", &|p| p.lockout.max_lock_secs = 1);
    add("critical by manager", &|p| {
        p.risk.critical.min_approver_role = Role::Manager
    });
    add("viewer approves", &|p| {
        p.risk.low.min_approver_role = Role::Viewer
    });
    add("host with scheme", &|p| {
        p.network_egress
            .allowed_hosts
            .insert("https://example.com".into());
    });
    add("host with path", &|p| {
        p.network_egress
            .allowed_hosts
            .insert("example.com/x".into());
    });
    add("empty host", &|p| {
        p.network_egress.allowed_hosts.insert(String::new());
    });
    for (name, p) in &cases {
        assert!(
            matches!(p.validate(), Err(SecurityError::Invalid(_))),
            "{name} must be rejected"
        );
    }
    let mut fine = ok();
    fine.network_egress
        .allowed_hosts
        .insert("api.example.com".into());
    fine.network_egress
        .allowed_hosts
        .insert("*.example.org".into());
    fine.network_egress.default = EgressDefault::AllowListedOnly;
    fine.validate().unwrap();
}

#[test]
fn lockout_durations_double_up_to_the_cap() {
    let l = LockoutPolicy {
        max_attempts: 5,
        base_lock_secs: 30,
        max_lock_secs: 900,
    };
    let got: Vec<Option<u64>> = (0..=12).map(|n| l.lock_secs(n)).collect();
    assert_eq!(
        got,
        [
            None,
            None,
            None,
            None,
            None,
            Some(30),
            Some(60),
            Some(120),
            Some(240),
            Some(480),
            Some(900),
            Some(900),
            Some(900)
        ]
    );
    assert_eq!(l.lock_secs(u32::MAX), Some(900), "no overflow");
}
