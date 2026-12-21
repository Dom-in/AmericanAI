//! The permission matrix, cell by cell, against an independently written
//! expectation, plus the rules around it.

mod matrix;
mod rules;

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
company.handbook_edit        Y O N N N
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
run.view                     Y Y S S S
run.rewind                   Y Y S N N
files.restore                Y Y S N N
run.note                     Y Y S N N
employee.message             Y Y S N N
run.compact                  Y Y S N N
work.pause                   Y Y S S N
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
owner_data.view              Y Y N N N
agent.propose_task           N N N N N
agent.propose_recruitment    N N N N N
";

/// Actions that need a recent password check under the default policy.
const EXPECTED_REAUTH: &[&str] = &[
    "policy.change",
    "backup.restore",
    "user.manage",
    "app_lock.change",
    "company.delete",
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
        CompanyView | CompanyUpdate | CompanyDelete | CompanyHandbookEdit => {
            Resource::Company(company)
        }
        CompanyCreate | EmergencyStop | EmergencyResume | AppLockChange | SettingsChange
        | OwnerDataView | UserView => Resource::App,
        EmployeeView
        | EmployeeHire
        | EmployeeUpdate
        | EmployeeRetire
        | EmployeeGrantPermissions
        | EmployeeMessage
        | WorkPause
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
        RunView | RunRewind | FilesRestore | RunNote | RunCompact => Resource::Run {
            company: Some(company),
            run: None,
        },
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
