//! Authorisation of actions: one function, one table.
//!
//! [`authorize`] is pure: it reads nothing but its arguments, so the same
//! inputs always give the same [`Decision`]. [`crate::SecurityService::authorize`]
//! wraps it with the live policy, the clock and a check that the session behind
//! a human actor has not been revoked.
//!
//! Order of evaluation:
//! 1. Emergency stop is allowed for any human and for the system, before
//!    anything else is looked at.
//! 2. Non-human actors go through `non_human_decision`, a closed allow-list
//!    that does not consult the role matrix at all. Editing the matrix can
//!    therefore never grant a human-only action to an AI employee.
//! 3. Humans are looked up in [`MATRIX`]. An action with no row is denied.
//! 4. Company scope, the cross-cutting rules (who may manage which user,
//!    policy floors for approvals and installs) and re-authentication.

use crate::actor::{Actor, AuthStrength, HumanActor};
use crate::clock::secs_between;
use crate::ids::UserId;
use crate::policy::{PackageInstallPolicy, SecurityPolicy};
use crate::roles::{CompanyScope, Role};
use aai_core::RiskLevel;
use aai_core::id::{AccountId, CompanyId, DeviceId, EmployeeId, TaskId};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// Everything a principal can ask to do that this crate rules on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    // Provider accounts and API keys.
    AccountView,
    AccountManage,
    // Companies.
    CompanyView,
    CompanyCreate,
    CompanyUpdate,
    CompanyDelete,
    // AI employees.
    EmployeeView,
    EmployeeHire,
    EmployeeUpdate,
    EmployeeRetire,
    /// Widen an AI employee's tool permissions or decision authority.
    EmployeeGrantPermissions,
    // Tasks.
    TaskView,
    TaskCreate,
    TaskUpdate,
    TaskCancel,
    TaskDelete,
    // Approval requests raised by AI employees.
    ApprovalView,
    ApprovalReject,
    ApproveLow,
    ApproveMedium,
    ApproveHigh,
    ApproveCritical,
    // Security policy.
    PolicyView,
    PolicyChange,
    // Emergency stop.
    EmergencyStop,
    EmergencyResume,
    // Backups.
    BackupCreate,
    BackupRestore,
    // Extensions.
    PackageInstall,
    McpServerInstall,
    // Bridge devices.
    DeviceView,
    DevicePair,
    DeviceRevoke,
    // Audit trail.
    AuditView,
    AuditExport,
    AuditArchive,
    // Local users.
    UserView,
    UserManage,
    /// Switch the app lock on or off (`AuthMode`).
    AppLockChange,
    /// Non-security application settings.
    SettingsChange,
    // What an AI employee may ask for (never a human action).
    AgentProposeTask,
    AgentProposeRecruitment,
}

impl Action {
    /// Every variant. `tests::authz` proves this list is complete.
    pub const ALL: [Action; 42] = [
        Action::AccountView,
        Action::AccountManage,
        Action::CompanyView,
        Action::CompanyCreate,
        Action::CompanyUpdate,
        Action::CompanyDelete,
        Action::EmployeeView,
        Action::EmployeeHire,
        Action::EmployeeUpdate,
        Action::EmployeeRetire,
        Action::EmployeeGrantPermissions,
        Action::TaskView,
        Action::TaskCreate,
        Action::TaskUpdate,
        Action::TaskCancel,
        Action::TaskDelete,
        Action::ApprovalView,
        Action::ApprovalReject,
        Action::ApproveLow,
        Action::ApproveMedium,
        Action::ApproveHigh,
        Action::ApproveCritical,
        Action::PolicyView,
        Action::PolicyChange,
        Action::EmergencyStop,
        Action::EmergencyResume,
        Action::BackupCreate,
        Action::BackupRestore,
        Action::PackageInstall,
        Action::McpServerInstall,
        Action::DeviceView,
        Action::DevicePair,
        Action::DeviceRevoke,
        Action::AuditView,
        Action::AuditExport,
        Action::AuditArchive,
        Action::UserView,
        Action::UserManage,
        Action::AppLockChange,
        Action::SettingsChange,
        Action::AgentProposeTask,
        Action::AgentProposeRecruitment,
    ];

    /// The approval action for a request of the given risk.
    pub fn approve(risk: RiskLevel) -> Self {
        match risk {
            RiskLevel::Low => Action::ApproveLow,
            RiskLevel::Medium => Action::ApproveMedium,
            RiskLevel::High => Action::ApproveHigh,
            RiskLevel::Critical => Action::ApproveCritical,
        }
    }

    /// The risk level approved by this action, if it is an approval.
    pub fn approval_risk(self) -> Option<RiskLevel> {
        match self {
            Action::ApproveLow => Some(RiskLevel::Low),
            Action::ApproveMedium => Some(RiskLevel::Medium),
            Action::ApproveHigh => Some(RiskLevel::High),
            Action::ApproveCritical => Some(RiskLevel::Critical),
            _ => None,
        }
    }

    fn row(self) -> Option<&'static Row> {
        MATRIX.iter().find(|r| r.action == self)
    }

    /// Stable dotted name used in the audit trail, e.g. `policy.change`.
    pub fn as_str(self) -> &'static str {
        self.row().map(|r| r.name).unwrap_or("unlisted")
    }

    /// How risky the action itself is; recorded with every audit entry.
    pub fn risk(self) -> RiskLevel {
        self.row().map(|r| r.risk).unwrap_or(RiskLevel::Critical)
    }

    /// True when the action needs a recent password check no matter what the
    /// policy says (the policy can add actions, never remove these).
    pub fn always_requires_reauth(self) -> bool {
        self.row().map(|r| r.reauth).unwrap_or(true)
    }
}

/// What an action is aimed at. Carries the company so scope can be checked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Resource {
    /// The installation as a whole.
    App,
    Company(CompanyId),
    Employee {
        company: CompanyId,
        employee: Option<EmployeeId>,
    },
    Task {
        company: CompanyId,
        task: Option<TaskId>,
    },
    /// An approval request; `company` is `None` for requests outside any company.
    Approval {
        company: Option<CompanyId>,
        id: Option<String>,
    },
    Account(Option<AccountId>),
    /// A local user and the role they hold, or would hold after the change.
    User {
        user: Option<UserId>,
        role: Role,
    },
    Device(Option<DeviceId>),
    Package {
        name: String,
    },
    AuditLog {
        company: Option<CompanyId>,
    },
    Policy,
    Backup,
}

impl Resource {
    /// The company the resource belongs to, when it belongs to one.
    pub fn company(&self) -> Option<CompanyId> {
        match self {
            Resource::Company(c) => Some(*c),
            Resource::Employee { company, .. } | Resource::Task { company, .. } => Some(*company),
            Resource::Approval { company, .. } | Resource::AuditLog { company } => *company,
            _ => None,
        }
    }

    /// Short type name stored in the audit trail.
    pub fn kind(&self) -> &'static str {
        match self {
            Resource::App => "app",
            Resource::Company(_) => "company",
            Resource::Employee { .. } => "employee",
            Resource::Task { .. } => "task",
            Resource::Approval { .. } => "approval",
            Resource::Account(_) => "account",
            Resource::User { .. } => "user",
            Resource::Device(_) => "device",
            Resource::Package { .. } => "package",
            Resource::AuditLog { .. } => "audit_log",
            Resource::Policy => "policy",
            Resource::Backup => "backup",
        }
    }

    /// The identifier stored in the audit trail, when there is one.
    pub fn id(&self) -> Option<String> {
        match self {
            Resource::Company(c) => Some(c.to_string()),
            Resource::Employee { employee, .. } => employee.map(|e| e.to_string()),
            Resource::Task { task, .. } => task.map(|t| t.to_string()),
            Resource::Approval { id, .. } => id.clone(),
            Resource::Account(a) => a.map(|a| a.to_string()),
            Resource::User { user, .. } => user.map(|u| u.to_string()),
            Resource::Device(d) => d.map(|d| d.to_string()),
            Resource::Package { name } => Some(name.clone()),
            Resource::App | Resource::AuditLog { .. } | Resource::Policy | Resource::Backup => None,
        }
    }
}

/// The outcome of an authorisation check.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "decision", rename_all = "snake_case")]
pub enum Decision {
    Allow,
    Deny {
        reason: String,
    },
    /// The actor may not do this alone. Someone holding role `by` or higher has
    /// to perform it. This crate does not queue such requests; the caller
    /// decides how to route them.
    RequiresApproval {
        by: Role,
    },
    /// Allowed for this user, but only within the re-authentication window.
    /// Call `SessionAuthority::reauthenticate` and try again.
    RequiresReauth,
}

impl Decision {
    pub fn is_allowed(&self) -> bool {
        matches!(self, Decision::Allow)
    }

    fn deny(reason: impl Into<String>) -> Self {
        Decision::Deny {
            reason: reason.into(),
        }
    }
}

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
    row(Action::CompanyDelete,            "company.delete",             H, false, [Yes, ASK_OWNER, No,        No,      No ]),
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
    row(Action::AgentProposeTask,         "agent.propose_task",         L, false, [No,  No,        No,        No,      No ]),
    row(Action::AgentProposeRecruitment,  "agent.propose_recruitment",  M, false, [No,  No,        No,        No,      No ]),
];

/// What actors that are not human may do. A closed allow-list: everything not
/// named here is denied, and the role matrix is never consulted.
///
/// * `System` may create backups (scheduled backups). Its emergency stop is
///   handled before this function is reached.
/// * An AI employee may *propose* a task or a hire when the policy lets agents
///   do so. A proposal is not an execution: `aai-tasks` and `aai-org` still
///   apply their own rules and approvals.
/// * A paired device may do nothing here; `aai-bridge` grants govern devices.
fn non_human_decision(policy: &SecurityPolicy, actor: &Actor, action: Action) -> Decision {
    let who = match actor {
        Actor::Employee(_) => "an AI employee",
        Actor::System => "the system",
        Actor::Device(_) => "a paired device",
        Actor::Human(_) => return Decision::deny("internal: human actor on the non-human path"),
    };
    match (actor, action) {
        (Actor::System, Action::BackupCreate) => Decision::Allow,
        (Actor::Employee(_), Action::AgentProposeTask) if policy.agents.may_propose_tasks => {
            Decision::Allow
        }
        (Actor::Employee(_), Action::AgentProposeRecruitment)
            if policy.agents.may_propose_recruitment =>
        {
            Decision::Allow
        }
        (Actor::Employee(_), Action::AgentProposeTask | Action::AgentProposeRecruitment) => {
            Decision::deny(format!(
                "the security policy does not let AI employees do this ({})",
                action.as_str()
            ))
        }
        _ => Decision::deny(format!(
            "{} requires a human user; {who} cannot perform it",
            action.as_str()
        )),
    }
}

/// Decide whether `actor` may perform `action` on `resource` at `now` under `policy`.
pub fn authorize(
    policy: &SecurityPolicy,
    now: DateTime<Utc>,
    actor: &Actor,
    action: Action,
    resource: &Resource,
) -> Decision {
    // 1. Stopping is never blocked for a human or the system: no scope, no
    //    policy, no re-authentication.
    if action == Action::EmergencyStop && matches!(actor, Actor::Human(_) | Actor::System) {
        return Decision::Allow;
    }
    // 2. Non-humans never reach the role matrix.
    let Actor::Human(human) = actor else {
        return non_human_decision(policy, actor, action);
    };
    // 3. Default deny.
    let Some(row) = action.row() else {
        return Decision::deny(format!("{action:?} is not a listed action"));
    };
    let role = human.role();
    match row.cell(role) {
        Cell::No => return Decision::deny(format!("a {role} may not perform {}", row.name)),
        Cell::Ask(by) => return Decision::RequiresApproval { by },
        Cell::Scoped => {
            if let Some(denied) = check_scope(human, row, resource) {
                return denied;
            }
        }
        Cell::Yes => {}
    }
    // 4a. Nobody manages a user of their own rank or above, except owners.
    if action == Action::UserManage && role != Role::Owner {
        let target = match resource {
            Resource::User { role, .. } => *role,
            // Without a target the most protected role is assumed.
            _ => Role::Owner,
        };
        if target >= role {
            return Decision::RequiresApproval { by: Role::Owner };
        }
    }
    // 4b. The policy can raise who may approve a risk level, never lower it.
    let mut policy_reauth = policy.reauth_actions.contains(&action);
    if let Some(risk) = action.approval_risk() {
        let req = policy.risk.for_level(risk);
        if role < req.min_approver_role {
            return Decision::RequiresApproval {
                by: req.min_approver_role,
            };
        }
        policy_reauth |= req.require_reauth;
    }
    // 4c. A package policy of `deny` is a hard ceiling, also for owners: the
    //     owner changes the policy first, which is audited.
    if matches!(action, Action::PackageInstall | Action::McpServerInstall)
        && policy.package_install == PackageInstallPolicy::Deny
    {
        return Decision::deny("the security policy forbids installing packages and MCP servers");
    }
    // 5. Re-authentication. With no password configured (`AuthMode::Unlocked`)
    //    there is nothing to re-enter, so this step does not apply.
    if (row.reauth || policy_reauth)
        && human.auth() == AuthStrength::Password
        && secs_between(human.last_auth_at(), now) > policy.session.reauth_window_secs
    {
        return Decision::RequiresReauth;
    }
    Decision::Allow
}

fn check_scope(human: &HumanActor, row: &Row, resource: &Resource) -> Option<Decision> {
    let CompanyScope::Only(allowed) = human.scope() else {
        return None;
    };
    match resource.company() {
        Some(company) if allowed.contains(&company) => None,
        Some(company) => Some(Decision::deny(format!(
            "company {company} is outside this user's scope ({})",
            row.name
        ))),
        None => Some(Decision::deny(format!(
            "{} needs a company; this user is limited to specific companies",
            row.name
        ))),
    }
}
