//! The matrix itself and where re-authentication is required.

use super::*;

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
            | CompanyHandbookEdit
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
            | RunView
            | RunRewind
            | FilesRestore
            | RunNote
            | EmployeeMessage
            | RunCompact
            | WorkPause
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
            | OwnerDataView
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
    assert_eq!(checked, 51 * 5);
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
    // The five floors cannot be switched off by an empty policy list.
    let mut lax = SecurityPolicy::default();
    lax.reauth_actions.clear();
    lax.risk.critical.require_reauth = false;
    let owner = fresh(Role::Owner, CompanyScope::All);
    for action in [
        Action::PolicyChange,
        Action::BackupRestore,
        Action::UserManage,
        Action::AppLockChange,
        Action::CompanyDelete,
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
