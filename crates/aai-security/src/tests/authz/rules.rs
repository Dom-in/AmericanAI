//! Non-human actors, the emergency stop, rank and policy rules.

use super::*;

#[test]
fn non_human_actors_are_denied_everything_except_their_short_allow_list() {
    let policy = SecurityPolicy::default();
    let c = CompanyId::new();
    let employee = Actor::Employee(EmployeeId::new());
    let device = Actor::Device(DeviceId::new());
    let allowed: &[(&Actor, Action)] = &[
        (&Actor::System, Action::EmergencyStop),
        (&Actor::System, Action::BackupCreate),
        (&employee, Action::AgentProposeTask),
        (&employee, Action::AgentProposeRecruitment),
    ];
    let mut denied = 0;
    for actor in [&employee, &Actor::System, &device] {
        for action in Action::ALL {
            // Try every plausible resource, including the wrong ones.
            for res in [
                resource_for(action, c),
                Resource::App,
                Resource::User {
                    user: None,
                    role: Role::Viewer,
                },
            ] {
                let got = authorize(&policy, t0(), actor, action, &res);
                if allowed.iter().any(|(a, x)| *a == actor && *x == action) {
                    assert_eq!(got, Decision::Allow, "{actor:?} / {action:?}");
                } else {
                    assert!(
                        matches!(got, Decision::Deny { .. }),
                        "{actor:?} / {action:?} must be denied, got {got:?}"
                    );
                    denied += 1;
                }
            }
        }
    }
    assert_eq!(denied, (47 * 3 - 4) * 3);
}

#[test]
fn agent_proposals_follow_the_policy_and_are_never_human_actions() {
    let mut policy = SecurityPolicy::default();
    policy.agents.may_propose_tasks = false;
    policy.agents.may_propose_recruitment = false;
    let c = CompanyId::new();
    let employee = Actor::Employee(EmployeeId::new());
    for action in [Action::AgentProposeTask, Action::AgentProposeRecruitment] {
        assert!(matches!(
            authorize(&policy, t0(), &employee, action, &resource_for(action, c)),
            Decision::Deny { .. }
        ));
        assert!(matches!(
            authorize(
                &policy,
                t0(),
                &fresh(Role::Owner, CompanyScope::All),
                action,
                &resource_for(action, c)
            ),
            Decision::Deny { .. }
        ));
    }
}

#[test]
fn emergency_stop_is_always_allowed_for_humans_and_the_system() {
    // The most hostile policy that still validates, a stale password, an
    // empty scope, a viewer: stop is still allowed.
    let mut policy = SecurityPolicy::default();
    policy.reauth_actions = Action::ALL.into_iter().collect();
    policy.package_install = PackageInstallPolicy::Deny;
    policy.risk.low.min_approver_role = Role::Owner;
    policy.validate().expect("valid");
    let late = add_secs(t0(), 10 * 365 * 24 * 3600);
    for role in ROLES {
        for auth in [AuthStrength::Password, AuthStrength::Unlocked] {
            for scope in [CompanyScope::All, CompanyScope::only([])] {
                let actor = human(role, scope, auth, t0());
                for res in [
                    Resource::App,
                    Resource::Policy,
                    Resource::Company(CompanyId::new()),
                ] {
                    assert_eq!(
                        authorize(&policy, late, &actor, Action::EmergencyStop, &res),
                        Decision::Allow,
                        "{role}"
                    );
                }
            }
        }
    }
    assert_eq!(
        authorize(
            &policy,
            late,
            &Actor::System,
            Action::EmergencyStop,
            &Resource::App
        ),
        Decision::Allow
    );
    // Resuming is the opposite: restricted, and subject to re-authentication.
    let manager = human(
        Role::Manager,
        CompanyScope::only([]),
        AuthStrength::Password,
        t0(),
    );
    assert_eq!(
        authorize(
            &policy,
            t0(),
            &manager,
            Action::EmergencyResume,
            &Resource::App
        ),
        Decision::RequiresApproval { by: Role::Admin }
    );
    let owner = fresh(Role::Owner, CompanyScope::All);
    assert_eq!(
        authorize(
            &policy,
            late,
            &owner,
            Action::EmergencyResume,
            &Resource::App
        ),
        Decision::RequiresReauth
    );
    for actor in [
        Actor::System,
        Actor::Employee(EmployeeId::new()),
        Actor::Device(DeviceId::new()),
    ] {
        assert!(matches!(
            authorize(
                &policy,
                t0(),
                &actor,
                Action::EmergencyResume,
                &Resource::App
            ),
            Decision::Deny { .. }
        ));
    }
}

#[test]
fn nobody_but_an_owner_manages_users_of_their_own_rank_or_above() {
    let policy = SecurityPolicy::default();
    let admin = fresh(Role::Admin, CompanyScope::All);
    let owner = fresh(Role::Owner, CompanyScope::All);
    for target in ROLES {
        let res = Resource::User {
            user: None,
            role: target,
        };
        assert_eq!(
            authorize(&policy, t0(), &owner, Action::UserManage, &res),
            Decision::Allow,
            "owner -> {target}"
        );
        let got = authorize(&policy, t0(), &admin, Action::UserManage, &res);
        if target >= Role::Admin {
            assert_eq!(
                got,
                Decision::RequiresApproval { by: Role::Owner },
                "admin -> {target}"
            );
        } else {
            assert_eq!(got, Decision::Allow, "admin -> {target}");
        }
    }
    // No target named: the strictest assumption applies.
    assert_eq!(
        authorize(&policy, t0(), &admin, Action::UserManage, &Resource::App),
        Decision::RequiresApproval { by: Role::Owner }
    );
}

#[test]
fn policy_can_tighten_approvals_but_not_loosen_them() {
    let c = CompanyId::new();
    let res = Resource::Approval {
        company: Some(c),
        id: None,
    };
    let member = fresh(Role::Member, CompanyScope::All);
    let admin = fresh(Role::Admin, CompanyScope::All);

    let mut strict = SecurityPolicy::default();
    strict.risk.medium.min_approver_role = Role::Admin;
    strict.risk.critical.min_approver_role = Role::Owner;
    assert_eq!(
        authorize(&strict, t0(), &member, Action::ApproveMedium, &res),
        Decision::RequiresApproval { by: Role::Admin }
    );
    assert_eq!(
        authorize(&strict, t0(), &admin, Action::ApproveMedium, &res),
        Decision::Allow
    );
    assert_eq!(
        authorize(&strict, t0(), &admin, Action::ApproveCritical, &res),
        Decision::RequiresApproval { by: Role::Owner }
    );

    // Setting the bar low does not let a member approve high risk: the matrix still says Manager.
    let mut lax = SecurityPolicy::default();
    lax.risk.high.min_approver_role = Role::Member;
    assert_eq!(
        authorize(&lax, t0(), &member, Action::ApproveHigh, &res),
        Decision::RequiresApproval { by: Role::Manager }
    );

    for risk in [
        RiskLevel::Low,
        RiskLevel::Medium,
        RiskLevel::High,
        RiskLevel::Critical,
    ] {
        assert_eq!(Action::approve(risk).approval_risk(), Some(risk));
    }
}

#[test]
fn package_policy_deny_is_a_ceiling_even_for_owners() {
    let mut policy = SecurityPolicy::default();
    policy.package_install = PackageInstallPolicy::Deny;
    let owner = fresh(Role::Owner, CompanyScope::All);
    for action in [Action::PackageInstall, Action::McpServerInstall] {
        let got = authorize(
            &policy,
            t0(),
            &owner,
            action,
            &Resource::Package { name: "x".into() },
        );
        assert!(matches!(got, Decision::Deny { .. }), "{got:?}");
    }
}

#[test]
fn risk_levels_of_sensitive_actions_are_at_least_high() {
    for a in [
        Action::AccountManage,
        Action::PolicyChange,
        Action::UserManage,
        Action::BackupRestore,
        Action::DevicePair,
        Action::EmployeeGrantPermissions,
        Action::AppLockChange,
        Action::ApproveCritical,
    ] {
        assert_eq!(a.risk(), RiskLevel::Critical, "{a:?}");
    }
    assert!(Action::CompanyDelete.risk() >= RiskLevel::High);
    assert!(Action::PackageInstall.risk() >= RiskLevel::High);
}
