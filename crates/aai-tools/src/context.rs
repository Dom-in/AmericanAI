//! Per-invocation context handed to the gatekeeper and to tools.

use crate::descriptor::PermissionSet;
use crate::grants::{Attendance, GrantCheck};
use crate::netscope::NetworkScope;
use crate::workspace::Workspace;
use aai_core::ApprovalPolicy;
use aai_core::id::{CompanyId, EmployeeId, RunId, TaskId};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tokio_util::sync::CancellationToken;

/// Who is calling, where, and under which rules.
///
/// The context is built by the runtime from stored state (the employee's
/// granted permissions, the company's policy). Nothing in it is ever derived
/// from model output.
#[derive(Clone)]
pub struct ToolContext {
    pub run_id: RunId,
    pub employee_id: EmployeeId,
    pub task_id: Option<TaskId>,
    pub company_id: Option<CompanyId>,
    /// The sandbox all file and process tools are confined to.
    pub workspace: Workspace,
    /// Permissions granted to the employee.
    pub permissions: PermissionSet,
    /// The company's approval policy.
    pub approval_policy: ApprovalPolicy,
    /// Shared emergency-stop flag; while set, every invocation is denied.
    pub emergency_stop: Arc<AtomicBool>,
    /// Cancels the running tool (and kills its process tree) when triggered.
    pub cancel: CancellationToken,
    /// Optional tighter bound than the tool's declared timeout.
    pub timeout: Option<Duration>,
    /// Standing and run grants. `None`: no grant ever applies, and the
    /// approval policy alone decides.
    pub grants: Option<Arc<dyn GrantCheck>>,
    /// Whether a person can answer an approval request for this run.
    pub attendance: Attendance,
    /// `attendance` and `delegated_by` were read from the work's records.
    /// False when they could not be read, or nobody said.
    pub origin_known: bool,
    /// Who delegated this work, nearest first. Empty when not delegated.
    pub delegated_by: Vec<EmployeeId>,
    /// The network allowlist of the run's third-party package content.
    /// `None`: the run carries none, and no package limit applies.
    pub network_scope: Option<Arc<NetworkScope>>,
    /// A person allowed this one call to send the secrets found in it. Set
    /// by [`crate::ToolRegistry::invoke_approved`] only.
    pub(crate) secrets_allowed: bool,
    /// The state of what it sends that the person decided on.
    pub(crate) allowed_state: Option<String>,
    /// The call cannot wait for a decision: whatever would be held for a
    /// person is refused instead, and no approval request is made.
    pub refuse_instead_of_holding: bool,
}

impl std::fmt::Debug for ToolContext {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ToolContext")
            .field("run_id", &self.run_id)
            .field("employee_id", &self.employee_id)
            .field("task_id", &self.task_id)
            .field("company_id", &self.company_id)
            .field("workspace", &self.workspace)
            .field("permissions", &self.permissions)
            .field("approval_policy", &self.approval_policy)
            .field("emergency_stop", &self.emergency_stop)
            .field("cancel", &self.cancel)
            .field("timeout", &self.timeout)
            .field("grants", &self.grants.is_some())
            .field("attendance", &self.attendance)
            .field("origin_known", &self.origin_known)
            .field("delegated_by", &self.delegated_by)
            .field("network_scope", &self.network_scope)
            .field("refuse_instead_of_holding", &self.refuse_instead_of_holding)
            .finish()
    }
}

impl ToolContext {
    /// A context with no permissions, the default approval policy and no task/company.
    pub fn new(run_id: RunId, employee_id: EmployeeId, workspace: Workspace) -> Self {
        Self {
            run_id,
            employee_id,
            task_id: None,
            company_id: None,
            workspace,
            permissions: PermissionSet::new(),
            approval_policy: ApprovalPolicy::default(),
            emergency_stop: Arc::new(AtomicBool::new(false)),
            cancel: CancellationToken::new(),
            timeout: None,
            grants: None,
            attendance: Attendance::Attended,
            origin_known: false,
            delegated_by: Vec::new(),
            network_scope: None,
            secrets_allowed: false,
            allowed_state: None,
            refuse_instead_of_holding: false,
        }
    }

    pub fn with_task(mut self, task_id: TaskId) -> Self {
        self.task_id = Some(task_id);
        self
    }

    pub fn with_company(mut self, company_id: CompanyId) -> Self {
        self.company_id = Some(company_id);
        self
    }

    pub fn with_permissions(mut self, permissions: PermissionSet) -> Self {
        self.permissions = permissions;
        self
    }

    pub fn with_policy(mut self, policy: ApprovalPolicy) -> Self {
        self.approval_policy = policy;
        self
    }

    /// Share an application-wide emergency-stop flag.
    pub fn with_emergency_stop(mut self, flag: Arc<AtomicBool>) -> Self {
        self.emergency_stop = flag;
        self
    }

    pub fn with_cancel(mut self, cancel: CancellationToken) -> Self {
        self.cancel = cancel;
        self
    }

    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = Some(timeout);
        self
    }

    /// Consult standing and run grants before the approval policy.
    pub fn with_grants(mut self, grants: Arc<dyn GrantCheck>) -> Self {
        self.grants = Some(grants);
        self
    }

    pub fn with_attendance(mut self, attendance: Attendance) -> Self {
        self.attendance = attendance;
        self
    }

    /// The delegation chain, nearest delegator first.
    pub fn with_delegated_by(mut self, chain: Vec<EmployeeId>) -> Self {
        self.delegated_by = chain;
        self
    }

    /// Limit the run's network calls to what its third-party packages were granted.
    pub fn with_network_scope(mut self, scope: Arc<NetworkScope>) -> Self {
        self.network_scope = Some(scope);
        self
    }

    /// Whether a person allowed the secrets found in this very call. A tool
    /// with rules of its own against secrets lets them pass then.
    pub fn secrets_allowed(&self) -> bool {
        self.secrets_allowed
    }

    /// The [`crate::Outgoing::state`] the person decided on. A tool that
    /// gave one sends that and nothing newer.
    pub fn allowed_state(&self) -> Option<&str> {
        self.allowed_state.as_deref()
    }

    /// For a call nothing can come back to later, such as an automation's
    /// check: refuse what a person would have to approve first.
    pub fn refusing_instead_of_holding(mut self) -> Self {
        self.refuse_instead_of_holding = true;
        self
    }

    /// Attendance and delegation come from the work's records.
    pub fn with_origin_known(mut self, known: bool) -> Self {
        self.origin_known = known;
        self
    }

    pub fn emergency_stopped(&self) -> bool {
        self.emergency_stop.load(Ordering::SeqCst)
    }

    pub fn has_permission(&self, permission: &str) -> bool {
        self.permissions.has(permission)
    }
}
