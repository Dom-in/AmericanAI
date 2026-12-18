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
    ApprovalId, ApprovalStatus, Effect, PermissionSet, ToolContext, ToolRegistry, ToolResult,
    ToolStatus, Workspace, perm,
};
use async_trait::async_trait;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, RwLock};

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
        _ => &[],
    }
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
        .filter(|t| role_permissions(t).is_empty())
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
        .cloned()
        .collect()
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
    /// Each company works in its own folder under this directory.
    workspaces: PathBuf,
    emergency_stop: Arc<AtomicBool>,
    grants: RwLock<HashMap<RunId, Grant>>,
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
        }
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
        Ok(())
    }

    async fn finished(&self, run: &Run) {
        if let Ok(mut g) = self.grants.write() {
            g.remove(&run.id);
        }
    }
}

#[async_trait]
impl ToolExecutor for RegistryTools {
    fn specs(&self, run: &Run) -> Vec<ToolSpec> {
        self.grant(run.id)
            .map(|g| self.registry.specs_for(&g.permissions))
            .unwrap_or_default()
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
            .with_emergency_stop(self.emergency_stop.clone());
        if let Some(t) = run.task_id {
            ctx = ctx.with_task(t);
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
        _ => ToolOutput {
            content: result.render_for_model(),
            is_error: result.status != ToolStatus::Success,
            files_modified: result.files_modified.clone(),
            held_for_approval: None,
        },
    }
}
