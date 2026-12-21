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
use aai_core::id::{AccountId, CompanyId, DeviceId, EmployeeId, RunId, TaskId};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

mod matrix;

pub use matrix::{Cell, MATRIX, Row};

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
    /// Change a company's handbook: the standing instructions every
    /// employee of the company is given. Owners only; it never grants a
    /// permission.
    CompanyHandbookEdit,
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
    // Runs and the files they changed (aai-undo).
    /// Read a run: its transcript, file changes, rewind preview and report.
    RunView,
    /// Rewind a run to an earlier step: transcript and files go back.
    RunRewind,
    /// Put files a run changed back as they were before it.
    FilesRestore,
    /// Send a note to a run: guidance read at its next step. Never a grant.
    RunNote,
    /// Read and write in the owner's conversation with an AI employee.
    /// A message is never an approval and never a grant.
    EmployeeMessage,
    /// Condense the older messages a run sends to its model.
    RunCompact,
    /// Hold new work of an employee, a department or a company. Resuming is
    /// not covered.
    WorkPause,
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
    /// Read what is the owner's own across every company: the assistant,
    /// model chats, the digest and usage. Owner and admin only, whatever
    /// a user's company scope.
    OwnerDataView,
    // What an AI employee may ask for (never a human action).
    AgentProposeTask,
    AgentProposeRecruitment,
}

impl Action {
    /// Every variant. `tests::authz` proves this list is complete.
    pub const ALL: [Action; 50] = [
        Action::AccountView,
        Action::AccountManage,
        Action::CompanyView,
        Action::CompanyCreate,
        Action::CompanyUpdate,
        Action::CompanyDelete,
        Action::CompanyHandbookEdit,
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
        Action::RunView,
        Action::RunRewind,
        Action::FilesRestore,
        Action::RunNote,
        Action::EmployeeMessage,
        Action::RunCompact,
        Action::WorkPause,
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
        Action::OwnerDataView,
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
    /// A run and its file snapshots. `company` is `None` for a run outside
    /// any company; only users who cover every company may act on those.
    Run {
        company: Option<CompanyId>,
        run: Option<RunId>,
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
            Resource::Approval { company, .. }
            | Resource::AuditLog { company }
            | Resource::Run { company, .. } => *company,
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
            Resource::Run { .. } => "run",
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
            Resource::Run { run, .. } => run.map(|r| r.to_string()),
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
    // 2b. The owner's paired phone decides held actions below Critical and
    //     nothing else. It cannot re-enter a password, so actions that need
    //     re-authentication stay at the desk.
    let off_desk = human.auth().is_remote();
    match human.auth() {
        AuthStrength::PairedChannel if !paired_channel_may(action) => {
            return Decision::deny(format!(
                "{} cannot be done from a paired phone; use the desk",
                action.as_str()
            ));
        }
        AuthStrength::PairedChat if !paired_chat_may(action) => {
            return Decision::deny(format!(
                "{} cannot be done from a chat service; use the desk",
                action.as_str()
            ));
        }
        _ => {}
    }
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
    if (row.reauth || policy_reauth) && off_desk {
        return Decision::deny(format!("{} needs the password at the desk", row.name));
    }
    if (row.reauth || policy_reauth)
        && human.auth() == AuthStrength::Password
        && secs_between(human.last_auth_at(), now) > policy.session.reauth_window_secs
    {
        return Decision::RequiresReauth;
    }
    Decision::Allow
}

/// What a [`AuthStrength::PairedChannel`] actor may do: decide held
/// actions below Critical. Stopping is handled before this is reached.
fn paired_channel_may(action: Action) -> bool {
    matches!(
        action,
        Action::ApprovalView
            | Action::ApprovalReject
            | Action::ApproveLow
            | Action::ApproveMedium
            | Action::ApproveHigh
    )
}

/// What a [`AuthStrength::PairedChat`] actor may do: read tasks, write to
/// employees, create tasks and pause work. No approval, grant, setting,
/// resume or release. Stopping is handled before this is reached.
fn paired_chat_may(action: Action) -> bool {
    matches!(
        action,
        Action::TaskView | Action::TaskCreate | Action::EmployeeMessage | Action::WorkPause
    )
}

fn check_scope(human: &HumanActor, row: &Row, resource: &Resource) -> Option<Decision> {
    let CompanyScope::Only(allowed) = human.scope() else {
        return None;
    };
    match resource.company() {
        Some(company) if allowed.contains(&company) => None,
        // The company is not named: whoever asked by id for a run or task of
        // another company must not learn which one it is. The audit entry
        // carries it.
        Some(_) => Some(Decision::deny(format!(
            "this belongs to a company outside this user's scope ({})",
            row.name
        ))),
        None => Some(Decision::deny(format!(
            "{} needs a company; this user is limited to specific companies",
            row.name
        ))),
    }
}
