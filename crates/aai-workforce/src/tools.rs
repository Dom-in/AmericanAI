//! Gives agent runs the tool registry, under the employee's permissions.
//!
//! The model only ever proposes a tool call. Whether it runs is decided by
//! the registry's gatekeeper from a grant that this layer builds from stored
//! organisation data - never from anything the model says. A run with no
//! grant has no tools.
//!
//! Role grants map to exact registry permissions in [`permissions_for`]; the
//! tools behind them come from `aai-tools` (files, shell, cargo, http) and
//! `aai-toolkit` (git, web, research, memory, tasks, messages), registered
//! together by [`crate::register_workforce_tools`].

pub use crate::cancel::RunCancellation;
use crate::dispatch::RunPreparer;
use crate::folders::CompanyFolders;
use crate::run_context::{RunContextSource, RunGrantContext};
use aai_core::id::{CompanyId, EmployeeId, RunId, TaskId};
use aai_core::{ApprovalPolicy, CoreError, CoreResult};
use aai_gateway::ToolSpec;
use aai_org::OrgService;
use aai_runtime::{ApprovalResolution, Run, ToolEffect, ToolExecutor, ToolOutput};
use aai_toolkit::perm as tk;
use aai_tools::{
    ApprovalId, ApprovalStatus, Attendance, Effect, PermissionSet, ToolContext, ToolRegistry,
    ToolResult, ToolStatus, Workspace, perm,
};
use async_trait::async_trait;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, RwLock};

/// What one run may do: fixed when the run is prepared.
#[derive(Clone)]
struct Grant {
    employee: EmployeeId,
    permissions: PermissionSet,
    workspace: Workspace,
    policy: ApprovalPolicy,
    /// Attendance and delegation chain, for the grant check.
    context: RunGrantContext,
}

/// What an employee may do, before anything a single run adds.
struct Standing {
    permissions: PermissionSet,
    workspace: Workspace,
    policy: ApprovalPolicy,
}

/// What every employee holds as soon as it has any tool grant at all: it
/// cannot do its own task without reading it, reporting on it, reading its
/// inbox and keeping notes. Writes stay limited by the toolkit to the
/// employee's own task, inbox and memory scopes.
pub const BASELINE_PERMISSIONS: [&str; 5] = [
    tk::TASK_READ,
    tk::TASK_WRITE,
    tk::MESSAGE_READ,
    tk::MEMORY_READ,
    tk::MEMORY_WRITE,
];

/// The registry permissions one role-level grant carries. Unknown grants carry
/// nothing. `git` includes push and pull requests: both are High risk, so the
/// default approval policy holds them for a person.
fn role_permissions(org_tool: &str) -> &'static [&'static str] {
    match org_tool {
        "fs.read" => &[perm::FS_READ, perm::FS_LIST, perm::FS_SEARCH],
        "code.search" => &[perm::FS_LIST, perm::FS_SEARCH],
        "fs.write" | "docs.write" => &[
            perm::FS_WRITE,
            perm::FS_EDIT,
            perm::FS_MOVE,
            perm::FS_DELETE,
        ],
        "shell.run" => &[perm::SHELL_RUN, perm::SYS_INSPECT],
        "build.run" | "tests.run" => &[perm::BUILD_CARGO],
        "git" => &[tk::GIT_READ, tk::GIT_WRITE, tk::GIT_PUSH, tk::GIT_PR],
        "web.search" => &[tk::WEB_SEARCH, tk::WEB_FETCH],
        "web.fetch" => &[tk::WEB_FETCH, perm::HTTP_FETCH],
        "task.manage" => &[tk::TASK_PROPOSE],
        "message.send" => &[tk::MESSAGE_SEND],
        // Read-only reverse-engineering tools (aai-retools, `re.*`). The grant
        // and the registry permission are the same id (`aai_retools::perm::RE_ANALYZE`).
        "re.analyze" => &["re.analyze"],
        // Working through a vendor's CLI (`aai_extagent::PERM_EXTERNAL_AGENT`,
        // the same id). Its only tool passes on the owner's answer to a
        // question of that CLI; no model is offered it.
        "external_agent.run" => &["external_agent.run"],
        // Testing real Windows applications (crate::WintestToolset). Not in the
        // standard set: the owner allows it per company and grants it per employee.
        crate::wintest_tools::APP_TEST_GRANT => &crate::wintest_tools::APP_TEST_PERMISSIONS,
        _ => &[],
    }
}

/// The registry permission an extension grant carries: `mcp.<server slug>`
/// (the tools of one MCP server, see [`crate::McpToolset`]) or
/// `skill.<name>` / `skill.<package>/<name>` (one installed skill, see
/// [`crate::SkillPreparer`]). The grant maps to exactly itself. Anything
/// that is not a single, well-formed name - empty, a wildcard, whitespace,
/// another dot-separated level - carries nothing, so no grant can cover
/// several servers or skills, and none can name a built-in permission.
pub fn extension_permission(org_tool: &str) -> Option<&str> {
    let slug_ok = |s: &str| {
        !s.is_empty()
            && s.len() <= 64
            && s.chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
            && !s.starts_with('-')
    };
    if let Some(server) = org_tool.strip_prefix("mcp.") {
        return slug_ok(server).then_some(org_tool);
    }
    if let Some(skill) = org_tool.strip_prefix("skill.") {
        let ok = match skill.split_once('/') {
            Some((package, name)) => {
                !package.is_empty()
                    && package.len() <= 128
                    && package.chars().all(|c| {
                        c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '-' | '_')
                    })
                    && !package.starts_with('.')
                    && slug_ok(name)
            }
            None => slug_ok(skill),
        };
        return ok.then_some(org_tool);
    }
    None
}

/// Translate the organisation's role-level tool grants into the registry's
/// exact permissions, plus [`BASELINE_PERMISSIONS`] when there is any grant.
/// No grants (for example a suspended employee, whose effective tools are
/// empty) means no permissions at all. The elevated permissions
/// (`fs.sensitive`, `shell.unrestricted`, `http.local`) are never derived
/// from a role grant.
pub fn permissions_for(org_tools: &[String]) -> PermissionSet {
    let mut set = PermissionSet::new();
    if org_tools.is_empty() {
        return set;
    }
    for p in BASELINE_PERMISSIONS {
        set.grant(p);
    }
    for t in org_tools {
        for p in role_permissions(t) {
            set.grant(*p);
        }
        if let Some(p) = extension_permission(t) {
            set.grant(p);
        }
    }
    set
}

/// Role-level grants that map to no permission at all (for example `browser`
/// or `deploy`), so that the app can show them as granted but unavailable
/// rather than implying the employee can use them. The baseline is not
/// counted: it is not carried by any one grant.
pub fn unbacked_tools(org_tools: &[String]) -> Vec<String> {
    org_tools
        .iter()
        .filter(|t| role_permissions(t).is_empty() && extension_permission(t).is_none())
        .cloned()
        .collect()
}

/// Like [`unbacked_tools`], but against what `registry` actually holds: a
/// grant is unbacked when no registered tool requires any of its
/// permissions (for example `git` when the application registered no git
/// service).
pub fn unbacked_tools_in(registry: &ToolRegistry, org_tools: &[String]) -> Vec<String> {
    let required: HashSet<&str> = registry
        .descriptors()
        .into_iter()
        .map(|d| d.permission.as_str())
        .collect();
    org_tools
        .iter()
        .filter(|t| !role_permissions(t).iter().any(|p| required.contains(p)))
        // An MCP grant is backed when the registry holds a tool of that
        // server; skill grants are not backed by registry tools (they add
        // instructions, not tools), so the registry cannot judge them.
        .filter(|t| match extension_permission(t) {
            Some(p) if p.starts_with("mcp.") => !required.contains(p),
            Some(_) => false,
            None => true,
        })
        .cloned()
        .collect()
}

/// Narrows which granted tools a run's model is offered (for example, tools
/// of an MCP server whose approval was invalidated). A filter can only
/// withhold tools; calls are still decided by the registry's gatekeeper,
/// and a tool that refuses at call time should also be withheld here.
pub trait ToolOffer: Send + Sync {
    fn offered(&self, run: &Run, tool: &aai_tools::ToolDescriptor) -> bool;

    /// The same decision knowing the run's granted permissions (what
    /// [`RegistryTools`] calls). Defaults to [`Self::offered`].
    fn offered_with(
        &self,
        run: &Run,
        tool: &aai_tools::ToolDescriptor,
        _granted: &PermissionSet,
    ) -> bool {
        self.offered(run, tool)
    }
}

/// The folder a company's employees work in: `<workspaces>/<company id>`.
/// Runs not bound to a company use `<workspaces>/unassigned`.
pub fn company_workspace(workspaces: &Path, company: Option<CompanyId>) -> PathBuf {
    workspaces.join(
        company
            .map(|c| c.to_string())
            .unwrap_or_else(|| "unassigned".to_string()),
    )
}

/// [`ToolExecutor`] over the tool registry.
pub struct RegistryTools {
    registry: Arc<ToolRegistry>,
    org: OrgService,
    /// Each company works in its own folder.
    folders: CompanyFolders,
    emergency_stop: Arc<AtomicBool>,
    grants: RwLock<HashMap<RunId, Grant>>,
    offers: Vec<Arc<dyn ToolOffer>>,
    cancellation: RunCancellation,
    /// Standing and per-run approvals, asked before the approval policy.
    grant_check: Option<Arc<dyn aai_tools::GrantCheck>>,
    /// Attendance and delegation of each run, for the grant check.
    run_context: Option<Arc<dyn RunContextSource>>,
    /// The network limit of each run's third-party package content.
    network_scopes: Option<Arc<crate::RunNetworkScopes>>,
}

impl RegistryTools {
    pub fn new(
        registry: Arc<ToolRegistry>,
        org: OrgService,
        workspaces: impl Into<PathBuf>,
        emergency_stop: Arc<AtomicBool>,
    ) -> Self {
        Self {
            registry,
            org,
            folders: CompanyFolders::from(workspaces.into()),
            emergency_stop,
            grants: RwLock::new(HashMap::new()),
            offers: Vec::new(),
            cancellation: RunCancellation::new(),
            grant_check: None,
            run_context: None,
            network_scopes: None,
        }
    }

    /// Cancel running calls through `cancellation` (shared with whatever
    /// engages the emergency stop and stops runs). Without this, each
    /// instance has its own, reachable through [`Self::cancellation`].
    pub fn with_cancellation(mut self, cancellation: RunCancellation) -> Self {
        self.cancellation = cancellation;
        self
    }

    /// Honour the folders the owner chose for some companies.
    pub fn with_folders(mut self, folders: CompanyFolders) -> Self {
        self.folders = folders;
        self
    }

    /// What cancels this executor's running calls.
    pub fn cancellation(&self) -> &RunCancellation {
        &self.cancellation
    }

    /// Let standing and per-run approvals (`aai-security` grants) cover calls
    /// that would otherwise be held, and apply the hard-refused list to all.
    pub fn with_grant_check(mut self, check: Arc<dyn aai_tools::GrantCheck>) -> Self {
        self.grant_check = Some(check);
        self
    }

    /// Read each run's attendance and delegation chain when it is prepared,
    /// and give them to the grant check with every call. Without this, every
    /// run counts as attended and not delegated.
    pub fn with_run_context(mut self, source: Arc<dyn RunContextSource>) -> Self {
        self.run_context = Some(source);
        self
    }

    /// Confine each run's network calls to what its third-party packages were
    /// granted, as recorded by [`crate::SkillPreparer::with_network_scopes`].
    pub fn with_network_scopes(mut self, scopes: Arc<crate::RunNetworkScopes>) -> Self {
        self.network_scopes = Some(scopes);
        self
    }

    /// Offer a run's model only the granted tools every filter accepts.
    pub fn with_offer_filter(mut self, filter: Arc<dyn ToolOffer>) -> Self {
        self.offers.push(filter);
        self
    }

    /// The employee's permissions and when they ask a person, as both
    /// are stored now: what every run and every check is prepared with.
    async fn rules(&self, employee: EmployeeId) -> CoreResult<(PermissionSet, ApprovalPolicy)> {
        let org_tools = self
            .org
            .effective_tools(employee)
            .await
            .map_err(CoreError::from)?;
        let policy = self
            .org
            .approval_policy_of(employee)
            .await
            .map_err(CoreError::from)?;
        Ok((permissions_for(&org_tools), policy))
    }

    /// The rules a call is decided under. The emergency stop and
    /// the way to cancel it are added by [`ToolExecutor::execute`].
    fn context(
        &self,
        grant: Grant,
        run: RunId,
        task: Option<TaskId>,
        company: Option<CompanyId>,
    ) -> ToolContext {
        let mut ctx = ToolContext::new(run, grant.employee, grant.workspace)
            .with_permissions(grant.permissions)
            .with_policy(grant.policy)
            .with_attendance(grant.context.attendance)
            .with_delegated_by(grant.context.delegated_by)
            .with_origin_known(grant.context.origin_known);
        if let Some(t) = task {
            ctx = ctx.with_task(t);
        }
        if let Some(g) = &self.grant_check {
            ctx = ctx.with_grants(g.clone());
        }
        if let Some(c) = company {
            ctx = ctx.with_company(c);
        }
        ctx
    }

    /// The rules the calls of `employee` would be decided under in a new task,
    /// for [`ToolRegistry::preview`]. `context` says whose work it would be:
    /// the default is an ordinary task somebody follows in the app. Built by the same code as a run's; the
    /// emergency stop is left out, so the answer is what applies once it is
    /// released.
    pub async fn look_context(
        &self,
        employee: EmployeeId,
        company: CompanyId,
        workspace: Workspace,
        context: RunGrantContext,
    ) -> CoreResult<ToolContext> {
        let (permissions, policy) = self.rules(employee).await?;
        let grant = Grant {
            employee,
            permissions,
            workspace,
            policy,
            context,
        };
        Ok(self.context(grant, RunId::new(), Some(TaskId::new()), Some(company)))
    }

    /// Something was taken from `employee`: work already under way loses it
    /// now, not only when it is prepared the next time. Never adds anything.
    pub async fn take_back(&self, employee: EmployeeId) -> CoreResult<()> {
        let (now, policy) = self.rules(employee).await?;
        let mut grants = self
            .grants
            .write()
            .map_err(|_| CoreError::Internal("tool grants lock poisoned".into()))?;
        for g in grants.values_mut().filter(|g| g.employee == employee) {
            g.policy = g.policy.stricter(policy);
            g.permissions = g
                .permissions
                .iter()
                .filter(|p| now.has(p))
                .map(str::to_string)
                .collect();
        }
        Ok(())
    }

    fn grant(&self, run: RunId) -> Option<Grant> {
        self.grants.read().ok()?.get(&run).cloned()
    }

    /// What an employee may do for a company right now, from current
    /// organisation data.
    async fn standing(
        &self,
        employee: EmployeeId,
        company: Option<CompanyId>,
    ) -> CoreResult<Standing> {
        let (permissions, policy) = self.rules(employee).await?;
        let root = self.folders.ready(company).map_err(|e| {
            let folder = self.folders.of(company);
            CoreError::Internal(format!("cannot open workspace {}: {e}", folder.display()))
        })?;
        Ok(Standing {
            permissions,
            workspace: Workspace::new(&root).map_err(CoreError::from)?,
            policy,
        })
    }

    /// One call made for an employee by the app itself, outside any run of
    /// theirs: an automation looking whether something changed. It passes the
    /// same gatekeeper with the same permissions, company policy and emergency
    /// stop as the employee's own calls and is audited as theirs under `id`.
    /// What would wait for a person's approval is refused, because nothing
    /// would come back to it.
    pub async fn check_call(
        &self,
        id: RunId,
        employee: EmployeeId,
        company: CompanyId,
        tool: &str,
        arguments: serde_json::Value,
    ) -> CoreResult<ToolResult> {
        let standing = self.standing(employee, Some(company)).await?;
        let mut ctx = ToolContext::new(id, employee, standing.workspace)
            .with_company(company)
            .with_permissions(standing.permissions)
            .with_policy(standing.policy)
            .with_emergency_stop(self.emergency_stop.clone())
            .refusing_instead_of_holding();
        if let Some(g) = &self.grant_check {
            ctx = ctx.with_grants(g.clone());
        }
        Ok(self.registry.invoke(&ctx, tool, arguments).await)
    }
}

#[async_trait]
impl RunPreparer for RegistryTools {
    /// Build the run's grant from current organisation data. Called before
    /// every activation, so a permission removed since the last one is gone.
    async fn prepare(&self, run: &Run) -> CoreResult<()> {
        let mut standing = self.standing(run.employee_id, run.company_id).await?;
        // A model standing in for an agent app works in that task's folder
        // only, never in the rest of the company's (its main checkout, other
        // tasks' folders). A folder that is gone refuses the run.
        if let Some(s) = &run.state.stand_in {
            standing.workspace = Workspace::new(&s.workspace).map_err(|e| {
                CoreError::Conflict(format!(
                    "the task's folder {} cannot be opened: {e}",
                    s.workspace.display()
                ))
            })?;
        }
        let context = match &self.run_context {
            None => RunGrantContext::default(),
            Some(source) => source.context(run).await.unwrap_or_else(|e| {
                tracing::error!(run = %run.id, error = %e, "could not read the run's attendance; treating it as unattended");
                RunGrantContext {
                    attendance: Attendance::Unattended {
                        approver_reachable: false,
                    },
                    delegated_by: Vec::new(),
                    origin_known: false,
                }
            }),
        };
        let grant = Grant {
            employee: run.employee_id,
            permissions: standing.permissions,
            workspace: standing.workspace,
            policy: standing.policy,
            context,
        };
        self.grants
            .write()
            .map_err(|_| CoreError::Internal("tool grants lock poisoned".into()))?
            .insert(run.id, grant);
        // A Stop of an earlier activation does not carry over to this one.
        self.cancellation.begin_run(run.id);
        Ok(())
    }

    async fn finished(&self, run: &Run) {
        if let Ok(mut g) = self.grants.write() {
            g.remove(&run.id);
        }
        // This is called after every activation; "for this run" grants end
        // only when the run itself has ended (a run waiting for approval or
        // resources continues later with them).
        if run.status.is_terminal()
            && let Some(g) = &self.grant_check
        {
            g.run_ended(run.id).await;
        }
        self.cancellation.end_run(run.id);
    }
}

#[async_trait]
impl ToolExecutor for RegistryTools {
    fn specs(&self, run: &Run) -> Vec<ToolSpec> {
        let Some(grant) = self.grant(run.id) else {
            return Vec::new();
        };
        if self.offers.is_empty() {
            return self.registry.specs_for(&grant.permissions);
        }
        self.registry
            .descriptors_for(&grant.permissions)
            .into_iter()
            .filter(|d| {
                self.offers
                    .iter()
                    .all(|o| o.offered_with(run, d, &grant.permissions))
            })
            .map(aai_tools::ToolDescriptor::to_spec)
            .collect()
    }

    fn effect(&self, tool: &str) -> ToolEffect {
        match self.registry.get(tool).map(|t| t.descriptor().effect) {
            Some(Effect::Read) => ToolEffect::Read,
            Some(Effect::Write) => ToolEffect::Write,
            // Unknown tools are treated as the least repeatable kind.
            Some(Effect::External) | None => ToolEffect::External,
        }
    }

    async fn execute(&self, run: &Run, tool: &str, arguments: &serde_json::Value) -> ToolOutput {
        let Some(grant) = self.grant(run.id) else {
            return ToolOutput::error(
                "ERROR [permission_denied]: this run has not been granted any tools",
            );
        };
        let mut ctx = self
            .context(grant, run.id, run.task_id, run.company_id)
            .with_emergency_stop(self.emergency_stop.clone())
            .with_cancel(self.cancellation.run_token(run.id));
        if let Some(scope) = self.network_scopes.as_ref().and_then(|s| s.get(run.id)) {
            ctx = ctx.with_network_scope(scope);
        }
        let result = self.registry.invoke(&ctx, tool, arguments.clone()).await;
        tool_output(&result)
    }

    /// Looks the decision up in the approval store; never runs anything.
    /// Rejected: the reason given. Run after approval: its recorded outcome
    /// (the output itself is only known to whoever ran it, which should report
    /// it through `Engine::resolve_approval`). Pending, approved but not yet
    /// run, or being run right now: `None`, so the run keeps waiting.
    async fn approval_resolution(
        &self,
        _run: &Run,
        approval_id: &str,
    ) -> Option<ApprovalResolution> {
        let id: ApprovalId = approval_id.parse().ok()?;
        let request = match self.registry.approvals().get(id).await {
            Ok(r) => r?,
            Err(e) => {
                tracing::warn!(approval = %approval_id, error = %e, "could not look up an approval");
                return None;
            }
        };
        match request.status {
            ApprovalStatus::Pending | ApprovalStatus::Approved => None,
            ApprovalStatus::Rejected => Some(ApprovalResolution::Rejected {
                reason: request.decision_note,
            }),
            ApprovalStatus::Executed => {
                let outcome = match request.outcome {
                    Some(o) => o,
                    // Claimed but no outcome yet: still running, unless it has been far too long.
                    None if request
                        .executed_at
                        .is_some_and(|t| aai_core::now() - t > chrono::Duration::minutes(15)) =>
                    {
                        "unknown".to_string()
                    }
                    None => return None,
                };
                let ok = outcome == "success";
                let content = format!(
                    "A person approved this `{}` call and it was run once (outcome: {outcome}). Its output was not kept; \
                     inspect the current state if you need the details.",
                    request.tool
                );
                Some(ApprovalResolution::Approved {
                    output: if ok {
                        ToolOutput::ok(content)
                    } else {
                        ToolOutput::error(content)
                    },
                })
            }
        }
    }
}

/// What a run's model is shown for a registry result. A call held for
/// approval becomes a [`ToolOutput::held`], which stops the run until the
/// decision. Use this for the result of `ToolRegistry::invoke_approved` too,
/// when reporting it with `Engine::resolve_approval`.
pub fn tool_output(result: &ToolResult) -> ToolOutput {
    let mut out = output_of(result);
    out.masked_arguments = result.masked_arguments.clone();
    out
}

fn output_of(result: &ToolResult) -> ToolOutput {
    match (result.status, result.approval_id) {
        (ToolStatus::ApprovalPending, Some(id)) => {
            ToolOutput::held(result.render_for_model(), id.to_string())
        }
        (ToolStatus::ApprovalPending, None) => ToolOutput::error(format!(
            "NOT RUN: this action needs approval from a person, but no approval request could be recorded. {}",
            result.render_for_model()
        )),
        (ToolStatus::Error, _)
            if result
                .error
                .as_ref()
                .is_some_and(|e| e.code == aai_tools::ToolError::Cancelled.code()) =>
        {
            ToolOutput::cancelled(format!(
                "CANCELLED: `{}` was stopped by a person (emergency stop or Stop) before it finished. \
                 It may have partly taken effect. Inspect the current state before deciding whether to run it again.",
                result.tool
            ))
        }
        _ => ToolOutput {
            content: result.render_for_model(),
            is_error: result.status != ToolStatus::Success,
            files_modified: result.files_modified.clone(),
            held_for_approval: None,
            cancelled: false,
            masked_arguments: None,
        },
    }
}
