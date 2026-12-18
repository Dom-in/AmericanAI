//! The permission matrix, cell by cell, against an independently written
//! expectation, plus the rules around it.

use super::{human, t0};
use crate::actor::{Actor, AuthStrength};
use crate::authz::{Action, Cell, Decision, MATRIX, Resource, authorize};
use crate::clock::add_secs;
use crate::policy::{PackageInstallPolicy, SecurityPolicy};
use crate::roles::{CompanyScope, Role};
use aai_core::RiskLevel;
use aai_core::id::{CompanyId, DeviceId, EmployeeId};
use std::collections::{BTreeMap, BTreeSet};

/// The expected matrix, written by hand and kept apart from `MATRIX` so a
/// change to one without the other fails the build's tests.
///
/// Columns: Owner Admin Manager Member Viewer.
/// `Y` allowed everywhere, `S` allowed inside the user's company scope,
/// `N` denied, `O`/`A`/`M` needs approval by an Owner / Admin / Manager.
const EXPECTED: &str = "
account.view                 Y Y Y Y N
account.manage               Y Y N N N
company.view                 Y Y S S S
company.create               Y Y N N N
company.update               Y Y S N N
company.delete               Y O N N N
employee.view                Y Y S S S
employee.hire                Y Y S M N
employee.update              Y Y S N N
employee.retire              Y Y S N N
employee.grant_permissions   Y Y A N N
task.view                    Y Y S S S
task.create                  Y Y S S N
task.update                  Y Y S S N
task.cancel                  Y Y S S N
task.delete                  Y Y S N N
approval.view                Y Y S S S
approval.reject              Y Y S S N
approval.approve_low         Y Y S S N
approval.approve_medium      Y Y S S N
approval.approve_high        Y Y S M N
approval.approve_critical    Y Y A N N
policy.view                  Y Y Y Y N
policy.change                Y O N N N
emergency.stop               Y Y Y Y Y
emergency.resume             Y Y A N N
backup.create                Y Y N N N
backup.restore               Y O N N N
package.install              Y Y A N N
mcp_server.install           Y Y A N N
device.view                  Y Y Y N N
device.pair                  Y Y N N N
device.revoke                Y Y N N N
audit.view                   Y Y S N N
audit.export                 Y Y N N N
audit.archive                Y N N N N
user.view                    Y Y Y Y Y
user.manage                  Y Y N N N
app_lock.change              Y N N N N
settings.change              Y Y N N N
agent.propose_task           N N N N N
agent.propose_recruitment    N N N N N
";

/// Actions that need a recent password check under the default policy.
const EXPECTED_REAUTH: &[&str] = &[
    "policy.change",
    "backup.restore",
    "user.manage",
    "app_lock.change",
    "account.manage",
    "emergency.resume",
    "device.pair",
    "audit.archive",
    "approval.approve_critical",
];

const ROLES: [Role; 5] = [
    Role::Owner,
    Role::Admin,
    Role::Manager,
    Role::Member,
    Role::Viewer,
];

fn expected() -> BTreeMap<String, Vec<char>> {
    EXPECTED
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| {
            let mut parts = l.split_whitespace();
            let name = parts.next().expect("name").to_string();
            let cells: Vec<char> = parts.map(|p| p.chars().next().expect("cell")).collect();
            assert_eq!(cells.len(), 5, "{name}");
            (name, cells)
        })
        .collect()
}

/// A resource of the right kind for the action, in `company`.
fn resource_for(action: Action, company: CompanyId) -> Resource {
    use Action::*;
    match action {
        AccountView | AccountManage => Resource::Account(None),
        CompanyView | CompanyUpdate | CompanyDelete => Resource::Company(company),
        CompanyCreate | EmergencyStop | EmergencyResume | AppLockChange | SettingsChange
        | UserView => Resource::App,
        EmployeeView
        | EmployeeHire
        | EmployeeUpdate
        | EmployeeRetire
        | EmployeeGrantPermissions
        | AgentProposeRecruitment => Resource::Employee {
            company,
            employee: None,
        },
        TaskView | TaskCreate | TaskUpdate | TaskCancel | TaskDelete | AgentProposeTask => {
            Resource::Task {
                company,
                task: None,
            }
        }
        ApprovalView | ApprovalReject | ApproveLow | ApproveMedium | ApproveHigh
        | ApproveCritical => Resource::Approval {
            company: Some(company),
            id: None,
        },
        PolicyView | PolicyChange => Resource::Policy,
        BackupCreate | BackupRestore => Resource::Backup,
        PackageInstall | McpServerInstall => Resource::Package {
            name: "some-package".into(),
        },
        DeviceView | DevicePair | DeviceRevoke => Resource::Device(None),
        AuditView | AuditExport | AuditArchive => Resource::AuditLog {
            company: Some(company),
        },
        UserManage => Resource::User {
            user: None,
            role: Role::Viewer,
        },
    }
}

fn scope_for(role: Role, companies: &[CompanyId]) -> CompanyScope {
    if role.is_installation_wide() {
        CompanyScope::All
    } else {
        CompanyScope::only(companies.iter().copied())
    }
}

fn fresh(role: Role, scope: CompanyScope) -> Actor {
    human(role, scope, AuthStrength::Password, t0())
}

#[test]
fn action_list_is_complete_and_every_action_has_exactly_one_row() {
    // Exhaustive match: adding a variant without touching this test does not compile.
    fn listed(a: Action) -> bool {
        use Action::*;
        match a {
            AccountView
            | AccountManage
            | CompanyView
            | CompanyCreate
            | CompanyUpdate
            | CompanyDelete
            | EmployeeView
            | EmployeeHire
            | EmployeeUpdate
            | EmployeeRetire
            | EmployeeGrantPermissions
            | TaskView
            | TaskCreate
            | TaskUpdate
            | TaskCancel
            | TaskDelete
            | ApprovalView
            | ApprovalReject
            | ApproveLow
            | ApproveMedium
            | ApproveHigh
            | ApproveCritical
            | PolicyView
            | PolicyChange
            | EmergencyStop
            | EmergencyResume
            | BackupCreate
            | BackupRestore
            | PackageInstall
            | McpServerInstall
            | DeviceView
            | DevicePair
            | DeviceRevoke
            | AuditView
            | AuditExport
            | AuditArchive
            | UserView
            | UserManage
            | AppLockChange
            | SettingsChange
            | AgentProposeTask
            | AgentProposeRecruitment => Action::ALL.contains(&a),
        }
    }
    let unique: BTreeSet<Action> = Action::ALL.into_iter().collect();
    assert_eq!(
        unique.len(),
        Action::ALL.len(),
        "Action::ALL has duplicates"
    );
    assert_eq!(MATRIX.len(), Action::ALL.len(), "one matrix row per action");
    for a in Action::ALL {
        assert!(listed(a));
        assert_eq!(MATRIX.iter().filter(|r| r.action == a).count(), 1, "{a:?}");
        assert_ne!(a.as_str(), "unlisted", "{a:?}");
    }
    let names: BTreeSet<&str> = MATRIX.iter().map(|r| r.name).collect();
    assert_eq!(names.len(), MATRIX.len(), "audit names are unique");
    let exp = expected();
    assert_eq!(
        exp.len(),
        Action::ALL.len(),
        "the expectation covers every action"
    );
    for name in exp.keys() {
        assert!(
            names.contains(name.as_str()),
            "unknown action in expectation: {name}"
        );
    }
}

#[test]
fn every_role_and_action_matches_the_expected_matrix() {
    let policy = SecurityPolicy::default();
    let mine = CompanyId::new();
    let other = CompanyId::new();
    let exp = expected();
    let mut checked = 0;
    for action in Action::ALL {
        let cells = &exp[action.as_str()];
        for (i, role) in ROLES.into_iter().enumerate() {
            let actor = fresh(role, scope_for(role, &[mine]));
            let got = authorize(&policy, t0(), &actor, action, &resource_for(action, mine));
            let what = format!("{role} / {}", action.as_str());
            match cells[i] {
                'Y' | 'S' => assert_eq!(got, Decision::Allow, "{what}"),
                'N' => assert!(matches!(got, Decision::Deny { .. }), "{what}: {got:?}"),
                'O' => assert_eq!(
                    got,
                    Decision::RequiresApproval { by: Role::Owner },
                    "{what}"
                ),
                'A' => assert_eq!(
                    got,
                    Decision::RequiresApproval { by: Role::Admin },
                    "{what}"
                ),
                'M' => assert_eq!(
                    got,
                    Decision::RequiresApproval { by: Role::Manager },
                    "{what}"
                ),
                c => panic!("bad cell {c}"),
            }
            // Scope: `S` cells are refused outside the user's companies and
            // when no company is named; `Y` cells do not care.
            if !role.is_installation_wide() && matches!(cells[i], 'Y' | 'S') {
                let elsewhere =
                    authorize(&policy, t0(), &actor, action, &resource_for(action, other));
                let company_bound = resource_for(action, other).company().is_some();
                if cells[i] == 'S' {
                    assert!(
                        company_bound,
                        "{what}: scoped actions must be tested with a company resource"
                    );
                    assert!(
                        matches!(elsewhere, Decision::Deny { .. }),
                        "{what} outside scope: {elsewhere:?}"
                    );
                    let nowhere = authorize(&policy, t0(), &actor, action, &Resource::App);
                    assert!(
                        matches!(nowhere, Decision::Deny { .. }),
                        "{what} without a company: {nowhere:?}"
                    );
                } else {
                    assert_eq!(elsewhere, Decision::Allow, "{what} is not company-bound");
                }
            }
            checked += 1;
        }
    }
    assert_eq!(checked, 42 * 5);
}

#[test]
fn matrix_cells_agree_with_the_expectation_symbol_for_symbol() {
    // The same comparison on the raw table, so a `Yes` that should be `Scoped`
    // is caught even where behaviour happens to coincide.
    let exp = expected();
    for row in MATRIX {
        let cells = &exp[row.name];
        for (i, role) in ROLES.into_iter().enumerate() {
            let symbol = match row.cell(role) {
                Cell::Yes => 'Y',
                Cell::Scoped => 'S',
                Cell::No => 'N',
                Cell::Ask(Role::Owner) => 'O',
                Cell::Ask(Role::Admin) => 'A',
                Cell::Ask(Role::Manager) => 'M',
                Cell::Ask(other) => panic!("unexpected approver {other}"),
            };
            // Owners and admins cover every company, so Y and S coincide for them.
            let want = if role.is_installation_wide() && cells[i] == 'S' {
                'Y'
            } else {
                cells[i]
            };
            assert_eq!(symbol, want, "{} / {role}", row.name);
        }
    }
}

#[test]
fn unscoped_members_and_viewers_are_allowed_in_any_company() {
    let policy = SecurityPolicy::default();
    let c = CompanyId::new();
    for role in [Role::Member, Role::Viewer] {
        let actor = fresh(role, CompanyScope::All);
        assert_eq!(
            authorize(
                &policy,
                t0(),
                &actor,
                Action::TaskView,
                &Resource::Task {
                    company: c,
                    task: None
                }
            ),
            Decision::Allow
        );
        assert_eq!(
            authorize(&policy, t0(), &actor, Action::CompanyView, &Resource::App),
            Decision::Allow
        );
    }
    // A manager with an empty scope can do nothing company-bound.
    let nobody = fresh(Role::Manager, CompanyScope::only([]));
    assert!(matches!(
        authorize(
            &policy,
            t0(),
            &nobody,
            Action::TaskView,
            &Resource::Task {
                company: c,
                task: None
            }
        ),
        Decision::Deny { .. }
    ));
}

#[test]
fn reauthentication_is_required_exactly_where_expected() {
    let policy = SecurityPolicy::default();
    let mine = CompanyId::new();
    let exp = expected();
    let stale = add_secs(t0(), policy.session.reauth_window_secs + 1);
    let edge = add_secs(t0(), policy.session.reauth_window_secs);
    for action in Action::ALL {
        for (i, role) in ROLES.into_iter().enumerate() {
            if !matches!(exp[action.as_str()][i], 'Y' | 'S') {
                continue;
            }
            let needs = EXPECTED_REAUTH.contains(&action.as_str());
            let what = format!("{role} / {}", action.as_str());
            let res = resource_for(action, mine);
            // Password session, password entered too long ago.
            let actor = fresh(role, scope_for(role, &[mine]));
            let got = authorize(&policy, stale, &actor, action, &res);
            assert_eq!(
                got,
                if needs {
                    Decision::RequiresReauth
                } else {
                    Decision::Allow
                },
                "{what} (stale)"
            );
            // Exactly at the end of the window it still counts.
            assert_eq!(
                authorize(&policy, edge, &actor, action, &res),
                Decision::Allow,
                "{what} (edge)"
            );
            // Unlocked mode has no password to re-enter.
            let unlocked = human(role, scope_for(role, &[mine]), AuthStrength::Unlocked, t0());
            assert_eq!(
                authorize(&policy, stale, &unlocked, action, &res),
                Decision::Allow,
                "{what} (unlocked)"
            );
        }
    }
    for name in EXPECTED_REAUTH {
        assert!(MATRIX.iter().any(|r| r.name == *name), "{name}");
    }
    // The four floors cannot be switched off by an empty policy list.
    let mut lax = SecurityPolicy::default();
    lax.reauth_actions.clear();
    lax.risk.critical.require_reauth = false;
    let owner = fresh(Role::Owner, CompanyScope::All);
    for action in [
        Action::PolicyChange,
        Action::BackupRestore,
        Action::UserManage,
        Action::AppLockChange,
    ] {
        assert!(action.always_requires_reauth());
        assert_eq!(
            authorize(&lax, stale, &owner, action, &resource_for(action, mine)),
            Decision::RequiresReauth,
            "{action:?}"
        );
    }
    assert_eq!(
        authorize(
            &lax,
            stale,
            &owner,
            Action::AccountManage,
            &Resource::Account(None)
        ),
        Decision::Allow
    );
}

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
    assert_eq!(denied, (42 * 3 - 4) * 3);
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
