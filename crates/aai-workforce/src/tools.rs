//! Gives agent runs the tool registry, under the employee's permissions.
//!
//! The model only ever proposes a tool call. Whether it runs is decided by
//! the registry's gatekeeper from a grant that this layer builds from stored
//! organisation data - never from anything the model says. A run with no
//! grant has no tools.

use crate::dispatch::RunPreparer;
use aai_core::id::RunId;
use aai_core::{ApprovalPolicy, CoreError, CoreResult};
use aai_gateway::ToolSpec;
use aai_org::OrgService;
use aai_runtime::{Run, ToolEffect, ToolExecutor, ToolOutput};
use aai_tools::{Effect, PermissionSet, ToolContext, ToolRegistry, ToolStatus, Workspace, perm};
use async_trait::async_trait;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, RwLock};

/// What one run may do: fixed when the run is prepared.
#[derive(Clone)]
struct Grant {
    permissions: PermissionSet,
    workspace: Workspace,
    policy: ApprovalPolicy,
}

/// Translate the organisation's role-level tool grants into the registry's
/// exact permissions. Anything not listed grants nothing. The elevated
/// permissions (`fs.sensitive`, `shell.unrestricted`, `http.local`) are never
/// derived from a role grant.
pub fn permissions_for(org_tools: &[String]) -> PermissionSet {
    let mut set = PermissionSet::new();
    for t in org_tools {
        let granted: &[&str] = match t.as_str() {
            "fs.read" => &[perm::FS_READ, perm::FS_LIST, perm::FS_SEARCH],
            "code.search" => &[perm::FS_LIST, perm::FS_SEARCH],
            "fs.write" | "docs.write" => &[perm::FS_WRITE, perm::FS_EDIT, perm::FS_MOVE, perm::FS_DELETE],
            "shell.run" => &[perm::SHELL_RUN, perm::SYS_INSPECT],
            "build.run" | "tests.run" => &[perm::BUILD_CARGO],
            "web.fetch" => &[perm::HTTP_FETCH],
            _ => &[],
        };
        for p in granted {
            set.grant(*p);
        }
    }
    set
}

/// Role-level grants that no tool implements yet (for example `git` or
/// `web.search`), so that the app can show them as granted but unavailable
/// rather than implying the employee can use them.
pub fn unbacked_tools(org_tools: &[String]) -> Vec<String> {
    org_tools.iter().filter(|t| permissions_for(std::slice::from_ref(*t)).iter().next().is_none()).cloned().collect()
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
    pub fn new(registry: Arc<ToolRegistry>, org: OrgService, workspaces: impl Into<PathBuf>, emergency_stop: Arc<AtomicBool>) -> Self {
        Self { registry, org, workspaces: workspaces.into(), emergency_stop, grants: RwLock::new(HashMap::new()) }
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
        let org_tools = self.org.effective_tools(run.employee_id).await.map_err(CoreError::from)?;
        let (policy, folder) = match run.company_id {
            Some(c) => (self.org.get_company(c).await.map_err(CoreError::from)?.policy.approval_policy, c.to_string()),
            None => (ApprovalPolicy::default(), "unassigned".to_string()),
        };
        let root = self.workspaces.join(folder);
        std::fs::create_dir_all(&root).map_err(|e| CoreError::Internal(format!("cannot create workspace {}: {e}", root.display())))?;
        let grant = Grant { permissions: permissions_for(&org_tools), workspace: Workspace::new(&root).map_err(CoreError::from)?, policy };
        self.grants.write().map_err(|_| CoreError::Internal("tool grants lock poisoned".into()))?.insert(run.id, grant);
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
        self.grant(run.id).map(|g| self.registry.specs_for(&g.permissions)).unwrap_or_default()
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
            return ToolOutput::error("ERROR [permission_denied]: this run has not been granted any tools");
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
        let content = match result.status {
            ToolStatus::ApprovalPending => format!(
                "NOT RUN: this action needs approval from a person before it can run (approval request {}). \
                 Do not retry it or look for another way to do the same thing. Continue with work that does not \
                 depend on it, or call report_blocker explaining what you are waiting for.",
                result.approval_id.map(|id| id.to_string()).unwrap_or_default()
            ),
            _ => result.render_for_model(),
        };
        ToolOutput { content, is_error: result.status != ToolStatus::Success, files_modified: result.files_modified }
    }
}
