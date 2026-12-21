//! The role matrix: which role may do what.

use super::*;

/// One cell of the permission matrix.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cell {
    /// Allowed, whatever the company.
    Yes,
    /// Allowed inside the user's company scope. A user limited to certain
    /// companies is refused when the resource names another company or none.
    Scoped,
    /// Not alone: needs someone with at least this role.
    Ask(Role),
    No,
}

/// One row of the permission matrix.
#[derive(Debug, Clone, Copy)]
pub struct Row {
    pub action: Action,
    /// Audit name.
    pub name: &'static str,
    /// Risk of the action itself.
    pub risk: RiskLevel,
    /// Always needs a recent password check.
    pub reauth: bool,
    /// Owner, Admin, Manager, Member, Viewer.
    pub cells: [Cell; 5],
}

impl Row {
    pub fn cell(&self, role: Role) -> Cell {
        match role {
            Role::Owner => self.cells[0],
            Role::Admin => self.cells[1],
            Role::Manager => self.cells[2],
            Role::Member => self.cells[3],
            Role::Viewer => self.cells[4],
        }
    }
}

const fn row(
    action: Action,
    name: &'static str,
    risk: RiskLevel,
    reauth: bool,
    cells: [Cell; 5],
) -> Row {
    Row {
        action,
        name,
        risk,
        reauth,
        cells,
    }
}

use Cell::{No, Scoped as Sc, Yes};
use RiskLevel::{Critical as C, High as H, Low as L, Medium as M};
const ASK_OWNER: Cell = Cell::Ask(Role::Owner);
const ASK_ADMIN: Cell = Cell::Ask(Role::Admin);
const ASK_MGR: Cell = Cell::Ask(Role::Manager);

/// THE permission matrix for human users. Columns: Owner, Admin, Manager,
/// Member, Viewer. This is the only place role permissions are defined;
/// `tests::authz` pins every cell.
#[rustfmt::skip]
pub const MATRIX: &[Row] = &[
    //  action                            audit name                    risk reauth  Owner Admin      Manager    Member   Viewer
    row(Action::AccountView,              "account.view",               L, false, [Yes, Yes,       Yes,       Yes,     No ]),
    row(Action::AccountManage,            "account.manage",             C, false, [Yes, Yes,       No,        No,      No ]),
    row(Action::CompanyView,              "company.view",               L, false, [Yes, Yes,       Sc,        Sc,      Sc ]),
    row(Action::CompanyCreate,            "company.create",             M, false, [Yes, Yes,       No,        No,      No ]),
    row(Action::CompanyUpdate,            "company.update",             M, false, [Yes, Yes,       Sc,        No,      No ]),
    row(Action::CompanyDelete,            "company.delete",             H, true,  [Yes, ASK_OWNER, No,        No,      No ]),
    row(Action::CompanyHandbookEdit,      "company.handbook_edit",      M, false, [Yes, ASK_OWNER, No,        No,      No ]),
    row(Action::EmployeeView,             "employee.view",              L, false, [Yes, Yes,       Sc,        Sc,      Sc ]),
    row(Action::EmployeeHire,             "employee.hire",              M, false, [Yes, Yes,       Sc,        ASK_MGR, No ]),
    row(Action::EmployeeUpdate,           "employee.update",            M, false, [Yes, Yes,       Sc,        No,      No ]),
    row(Action::EmployeeRetire,           "employee.retire",            H, false, [Yes, Yes,       Sc,        No,      No ]),
    row(Action::EmployeeGrantPermissions, "employee.grant_permissions", C, false, [Yes, Yes,       ASK_ADMIN, No,      No ]),
    row(Action::TaskView,                 "task.view",                  L, false, [Yes, Yes,       Sc,        Sc,      Sc ]),
    row(Action::TaskCreate,               "task.create",                L, false, [Yes, Yes,       Sc,        Sc,      No ]),
    row(Action::TaskUpdate,               "task.update",                L, false, [Yes, Yes,       Sc,        Sc,      No ]),
    row(Action::TaskCancel,               "task.cancel",                M, false, [Yes, Yes,       Sc,        Sc,      No ]),
    row(Action::TaskDelete,               "task.delete",                H, false, [Yes, Yes,       Sc,        No,      No ]),
    row(Action::RunView,                  "run.view",                   L, false, [Yes, Yes,       Sc,        Sc,      Sc ]),
    row(Action::RunRewind,                "run.rewind",                 H, false, [Yes, Yes,       Sc,        No,      No ]),
    row(Action::FilesRestore,             "files.restore",              H, false, [Yes, Yes,       Sc,        No,      No ]),
    row(Action::RunNote,                  "run.note",                   L, false, [Yes, Yes,       Sc,        No,      No ]),
    row(Action::EmployeeMessage,          "employee.message",           L, false, [Yes, Yes,       Sc,        No,      No ]),
    row(Action::RunCompact,               "run.compact",                L, false, [Yes, Yes,       Sc,        No,      No ]),
    row(Action::WorkPause,                "work.pause",                 M, false, [Yes, Yes,       Sc,        Sc,      No ]),
    row(Action::ApprovalView,             "approval.view",              L, false, [Yes, Yes,       Sc,        Sc,      Sc ]),
    row(Action::ApprovalReject,           "approval.reject",            L, false, [Yes, Yes,       Sc,        Sc,      No ]),
    row(Action::ApproveLow,               "approval.approve_low",       L, false, [Yes, Yes,       Sc,        Sc,      No ]),
    row(Action::ApproveMedium,            "approval.approve_medium",    M, false, [Yes, Yes,       Sc,        Sc,      No ]),
    row(Action::ApproveHigh,              "approval.approve_high",      H, false, [Yes, Yes,       Sc,        ASK_MGR, No ]),
    row(Action::ApproveCritical,          "approval.approve_critical",  C, false, [Yes, Yes,       ASK_ADMIN, No,      No ]),
    row(Action::PolicyView,               "policy.view",                L, false, [Yes, Yes,       Yes,       Yes,     No ]),
    row(Action::PolicyChange,             "policy.change",              C, true,  [Yes, ASK_OWNER, No,        No,      No ]),
    row(Action::EmergencyStop,            "emergency.stop",             H, false, [Yes, Yes,       Yes,       Yes,     Yes]),
    row(Action::EmergencyResume,          "emergency.resume",           H, false, [Yes, Yes,       ASK_ADMIN, No,      No ]),
    row(Action::BackupCreate,             "backup.create",              M, false, [Yes, Yes,       No,        No,      No ]),
    row(Action::BackupRestore,            "backup.restore",             C, true,  [Yes, ASK_OWNER, No,        No,      No ]),
    row(Action::PackageInstall,           "package.install",            H, false, [Yes, Yes,       ASK_ADMIN, No,      No ]),
    row(Action::McpServerInstall,         "mcp_server.install",         H, false, [Yes, Yes,       ASK_ADMIN, No,      No ]),
    row(Action::DeviceView,               "device.view",                L, false, [Yes, Yes,       Yes,       No,      No ]),
    row(Action::DevicePair,               "device.pair",                C, false, [Yes, Yes,       No,        No,      No ]),
    row(Action::DeviceRevoke,             "device.revoke",              H, false, [Yes, Yes,       No,        No,      No ]),
    row(Action::AuditView,                "audit.view",                 L, false, [Yes, Yes,       Sc,        No,      No ]),
    row(Action::AuditExport,              "audit.export",               M, false, [Yes, Yes,       No,        No,      No ]),
    row(Action::AuditArchive,             "audit.archive",              H, false, [Yes, No,        No,        No,      No ]),
    row(Action::UserView,                 "user.view",                  L, false, [Yes, Yes,       Yes,       Yes,     Yes]),
    row(Action::UserManage,               "user.manage",                C, true,  [Yes, Yes,       No,        No,      No ]),
    row(Action::AppLockChange,            "app_lock.change",            C, true,  [Yes, No,        No,        No,      No ]),
    row(Action::SettingsChange,           "settings.change",            M, false, [Yes, Yes,       No,        No,      No ]),
    row(Action::OwnerDataView,            "owner_data.view",            L, false, [Yes, Yes,       No,        No,      No ]),
    row(Action::AgentProposeTask,         "agent.propose_task",         L, false, [No,  No,        No,        No,      No ]),
    row(Action::AgentProposeRecruitment,  "agent.propose_recruitment",  M, false, [No,  No,        No,        No,      No ]),
];
