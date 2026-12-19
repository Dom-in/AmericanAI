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

use crate::dispatch::RunPreparer;
use aai_core::id::{CompanyId, RunId};
use aai_core::{ApprovalPolicy, CoreError, CoreResult};
use aai_gateway::ToolSpec;
use aai_org::OrgService;
use aai_runtime::{ApprovalResolution, Run, ToolEffect, ToolExecutor, ToolOutput};
use aai_toolkit::perm as tk;
use aai_tools::{
    ApprovalId, ApprovalStatus, CancellationToken, Effect, PermissionSet, ToolContext,
    ToolRegistry, ToolResult, ToolStatus, Workspace, perm,
};
use async_trait::async_trait;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, RwLock};

/// What one run may do: fixed when the run is prepared.
#[derive(Clone)]
struct Grant {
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

/// Cancels tool calls that are already running: the whole application's at
/// once (the emergency stop) or one run's (Stop).
///
/// One app-wide token, and under it one child token per run. Every tool call
/// of a run is given its run's token ([`ToolContext::with_cancel`]); the
/// registry aborts a call whose token is cancelled, which drops the call and
/// with it any process tree it started. While the emergency stop is engaged
/// the app-wide token stays cancelled, so a token handed out then is born
/// cancelled; [`Self::release`] puts a fresh one in place.
#[derive(Clone, Default)]
pub struct RunCancellation {
    inner: Arc<Mutex<CancelState>>,
}

#[derive(Default)]
struct CancelState {
    app: CancellationToken,
    runs: HashMap<RunId, CancellationToken>,
}

impl RunCancellation {
    pub fn new() -> Self {
        Self::default()
    }

    fn state(&self) -> std::sync::MutexGuard<'_, CancelState> {
        // A poisoned lock still holds valid tokens; stopping must keep working.
        self.inner.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Emergency stop: cancel every running tool call of every run, and any
    /// call started before [`Self::release`].
    pub fn stop_all(&self) {
        self.state().app.cancel();
    }

    /// The emergency stop was released: calls started from now on can run.
    pub fn release(&self) {
        let mut s = self.state();
        if s.app.is_cancelled() {
            s.app = CancellationToken::new();
            // Tokens of the old generation are cancelled; drop them so the
            // next activation of each run gets a live one.
            s.runs.clear();
        }
    }

    /// Whether the emergency stop is cancelling calls right now.
    pub fn is_stopped(&self) -> bool {
        self.state().app.is_cancelled()
    }

    /// A token for a call made outside any run (for example a person's
    /// approved call): cancelled by the emergency stop.
    pub fn app_token(&self) -> CancellationToken {
        self.state().app.child_token()
    }

    /// Start a fresh token for a run's activation, replacing any earlier one.
    pub fn begin_run(&self, run: RunId) -> CancellationToken {
        let mut s = self.state();
        let token = s.app.child_token();
        s.runs.insert(run, token.clone());
        token
    }

    /// The token a run's tool calls are given.
    pub fn run_token(&self, run: RunId) -> CancellationToken {
        let mut s = self.state();
        let app = s.app.clone();
        s.runs
            .entry(run)
            .or_insert_with(|| app.child_token())
            .clone()
    }

    /// Stop: cancel the run's tool calls that are running now. Returns
    /// whether the run had a token (that is, had been prepared).
    pub fn cancel_run(&self, run: RunId) -> bool {
        match self.state().runs.get(&run) {
            Some(t) => {
                t.cancel();
                true
            }
            None => false,
        }
    }

    /// The run's activation ended.
    pub fn end_run(&self, run: RunId) {
        self.state().runs.remove(&run);
    }
}

/// [`ToolExecutor`] over the tool registry.
pub struct RegistryTools {
    registry: Arc<ToolRegistry>,
    org: OrgService,
    /// Each company works in its own folder under this directory.
    workspaces: PathBuf,
    emergency_stop: Arc<AtomicBool>,
    grants: RwLock<HashMap<RunId, Grant>>,
    offers: Vec<Arc<dyn ToolOffer>>,
    cancellation: RunCancellation,
    /// Standing and per-run approvals, asked before the approval policy.
    grant_check: Option<Arc<dyn aai_tools::GrantCheck>>,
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
            workspaces: workspaces.into(),
            emergency_stop,
            grants: RwLock::new(HashMap::new()),
            offers: Vec::new(),
            cancellation: RunCancellation::new(),
            grant_check: None,
        }
    }

    /// Cancel running calls through `cancellation` (shared with whatever
    /// engages the emergency stop and stops runs). Without this, each
    /// instance has its own, reachable through [`Self::cancellation`].
    pub fn with_cancellation(mut self, cancellation: RunCancellation) -> Self {
        self.cancellation = cancellation;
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

    /// Offer a run's model only the granted tools every filter accepts.
    pub fn with_offer_filter(mut self, filter: Arc<dyn ToolOffer>) -> Self {
        self.offers.push(filter);
        self
    }

    fn grant(&self, run: RunId) -> Option<Grant> {
        self.grants.read().ok()?.get(&run).cloned()
    }
}

#[async_trait]
impl RunPreparer for RegistryTools {
    /// Build the run's grant from current organisation data. Called before
    /// every activation, so a permission removed since the last one is gone.
    async fn prepare(&self, run: &Run) -> CoreResult<()> {
        let org_tools = self
            .org
            .effective_tools(run.employee_id)
            .await
            .map_err(CoreError::from)?;
        let policy = match run.company_id {
            Some(c) => {
                self.org
                    .get_company(c)
                    .await
                    .map_err(CoreError::from)?
                    .policy
                    .approval_policy
            }
            None => ApprovalPolicy::default(),
        };
        let root = company_workspace(&self.workspaces, run.company_id);
        std::fs::create_dir_all(&root).map_err(|e| {
            CoreError::Internal(format!("cannot create workspace {}: {e}", root.display()))
        })?;
        let grant = Grant {
            permissions: permissions_for(&org_tools),
            workspace: Workspace::new(&root).map_err(CoreError::from)?,
            policy,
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
        let mut ctx = ToolContext::new(run.id, run.employee_id, grant.workspace)
            .with_permissions(grant.permissions)
            .with_policy(grant.policy)
            .with_emergency_stop(self.emergency_stop.clone())
            .with_cancel(self.cancellation.run_token(run.id));
        if let Some(t) = run.task_id {
            ctx = ctx.with_task(t);
        }
        if let Some(g) = &self.grant_check {
            ctx = ctx.with_grants(g.clone());
        }
        if let Some(c) = run.company_id {
            ctx = ctx.with_company(c);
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
        },
    }
}
