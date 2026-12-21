//! git for employees, with each company's worktrees inside that company's
//! workspace (`<workspaces>/<company id>/worktrees`), so the `fs.*` tools,
//! which are confined to the company workspace, can edit them.
//!
//! The toolkit's git tools hold one `WorktreeManager`, and a manager has one
//! managed root. The registry is shared by every company, so each `git.*` id
//! is registered once as a [`CompanyGitTool`] that hands the call to the
//! toolkit tool built for the run's company (built on first use, then kept).
//! Descriptors and risk assessment come from a prototype set: neither depends
//! on where worktrees are created, and assessment must stay free of side
//! effects, while building a company's set creates its workspace folder.

use crate::tools::company_workspace;
use aai_core::id::CompanyId;
use aai_git::{GitCli, GitService, WorktreeManager};
use aai_storage::Db;
use aai_toolkit::{GitTools, ToolkitServices, register_toolkit};
use aai_tools::{
    CallAssessment, Outgoing, Tool, ToolContext, ToolDescriptor, ToolError, ToolOutput,
    ToolRegistry, Workspace,
};
use async_trait::async_trait;
use serde_json::Value;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

/// Folder, inside each company workspace, under which worktrees are created.
pub const WORKTREES_DIR: &str = "worktrees";

/// The git services shared by every company, and where company workspaces live.
#[derive(Clone)]
pub struct CompanyGit {
    db: Db,
    service: GitService,
    cli: GitCli,
    workspaces: PathBuf,
    commit_email_domain: Option<String>,
}

impl CompanyGit {
    /// `workspaces` must be the same directory given to
    /// [`crate::RegistryTools::new`]; a call whose worktree root would fall
    /// outside the run's workspace is refused.
    pub fn new(db: Db, service: GitService, cli: GitCli, workspaces: impl Into<PathBuf>) -> Self {
        Self {
            db,
            service,
            cli,
            workspaces: workspaces.into(),
            commit_email_domain: None,
        }
    }

    /// Domain of the employees' no-reply commit addresses (the toolkit's default otherwise).
    pub fn with_commit_email_domain(mut self, domain: impl Into<String>) -> Self {
        self.commit_email_domain = Some(domain.into());
        self
    }

    /// `<workspaces>/<company>/worktrees`, in the same canonical form the
    /// run's [`Workspace`] uses. Creates the company workspace folder.
    pub fn worktree_root(&self, company: CompanyId) -> Result<PathBuf, ToolError> {
        let dir = company_workspace(&self.workspaces, Some(company));
        std::fs::create_dir_all(&dir).map_err(|e| {
            ToolError::Io(format!(
                "cannot create company workspace {}: {e}",
                dir.display()
            ))
        })?;
        Ok(Workspace::new(&dir)?.root().join(WORKTREES_DIR))
    }

    /// The worktree manager for one company.
    pub fn worktrees(&self, company: CompanyId) -> Result<WorktreeManager, ToolError> {
        Ok(WorktreeManager::new(
            self.db.pool().clone(),
            self.cli.clone(),
            self.worktree_root(company)?,
        )
        // A repository's first start point is read from its host.
        .with_hosts(std::sync::Arc::new(self.service.clone())))
    }

    /// The toolkit's git services for one company.
    pub fn tools_for(&self, company: CompanyId) -> Result<GitTools, ToolError> {
        Ok(self.git_tools(self.worktrees(company)?))
    }

    fn git_tools(&self, worktrees: WorktreeManager) -> GitTools {
        let mut tools = GitTools::new(self.service.clone(), worktrees);
        if let Some(domain) = &self.commit_email_domain {
            tools.commit_email_domain = domain.clone();
        }
        tools
    }

    /// The toolkit's git tools over `tools`, by id, in registration order.
    fn build(&self, tools: GitTools) -> Result<Vec<Arc<dyn Tool>>, ToolError> {
        let mut scratch = ToolRegistry::new(self.db.pool().clone());
        let mut services = ToolkitServices::new(self.db.clone());
        services.git = Some(tools);
        let ids = register_toolkit(&mut scratch, services)?;
        ids.iter()
            .map(|id| {
                scratch.get(id).cloned().ok_or_else(|| {
                    ToolError::Registration(format!(
                        "toolkit reported {id} but did not register it"
                    ))
                })
            })
            .collect()
    }

    /// Register every `git.*` tool, routed per company. Returns the ids.
    pub(crate) fn register(self, registry: &mut ToolRegistry) -> Result<Vec<String>, ToolError> {
        // Never executed: its worktree root is not a company workspace.
        let prototype_manager = WorktreeManager::new(
            self.db.pool().clone(),
            self.cli.clone(),
            self.workspaces.clone(),
        );
        let prototypes = self.build(self.git_tools(prototype_manager))?;
        let routes = Arc::new(Routes {
            git: self,
            sets: Mutex::new(HashMap::new()),
        });
        let mut ids = Vec::with_capacity(prototypes.len());
        for prototype in prototypes {
            let id = prototype.descriptor().id.clone();
            registry.register(CompanyGitTool {
                prototype,
                routes: routes.clone(),
            })?;
            ids.push(id);
        }
        Ok(ids)
    }
}

/// One company's toolkit git tools, by tool id.
type ToolSet = Arc<HashMap<String, Arc<dyn Tool>>>;

/// Each company's toolkit git tools.
struct Routes {
    git: CompanyGit,
    sets: Mutex<HashMap<CompanyId, ToolSet>>,
}

impl Routes {
    fn tool(&self, company: CompanyId, id: &str) -> Result<Arc<dyn Tool>, ToolError> {
        let mut sets = self
            .sets
            .lock()
            .map_err(|_| ToolError::Execution("the git tool table lock is poisoned".into()))?;
        let set = match sets.get(&company) {
            Some(set) => set.clone(),
            None => {
                let tools = self.git.build(self.git.tools_for(company)?)?;
                let set: ToolSet = Arc::new(
                    tools
                        .into_iter()
                        .map(|t| (t.descriptor().id.clone(), t))
                        .collect(),
                );
                sets.insert(company, set.clone());
                set
            }
        };
        set.get(id)
            .cloned()
            .ok_or_else(|| ToolError::UnknownTool(id.to_string()))
    }
}

/// One `git.*` tool, executed by the instance built for the run's company.
struct CompanyGitTool {
    prototype: Arc<dyn Tool>,
    routes: Arc<Routes>,
}

impl CompanyGitTool {
    fn for_run(&self, ctx: &ToolContext) -> Result<Arc<dyn Tool>, ToolError> {
        let company = ctx.company_id.ok_or_else(|| {
            ToolError::PolicyDenied("git tools work only in a run bound to a company: worktrees live in the company workspace".into())
        })?;
        let root = self.routes.git.worktree_root(company)?;
        if ctx.workspace.relative(&root).is_none() {
            return Err(ToolError::PolicyDenied(format!(
                "configuration error: this company's worktree folder {} is not inside the run's workspace {}, so file tools could not edit it",
                root.display(),
                ctx.workspace.root().display()
            )));
        }
        self.routes.tool(company, &self.prototype.descriptor().id)
    }
}

#[async_trait]
impl Tool for CompanyGitTool {
    fn descriptor(&self) -> &ToolDescriptor {
        self.prototype.descriptor()
    }

    fn outgoing_text(&self) -> Vec<String> {
        self.prototype.outgoing_text()
    }

    fn assess(&self, ctx: &ToolContext, args: &Value) -> Result<CallAssessment, ToolError> {
        self.prototype.assess(ctx, args)
    }

    fn sends_out(&self, args: &Value) -> bool {
        self.prototype.sends_out(args)
    }

    async fn outgoing(&self, ctx: &ToolContext, args: &Value) -> Result<Outgoing, ToolError> {
        self.for_run(ctx)?.outgoing(ctx, args).await
    }

    async fn execute(&self, ctx: &ToolContext, args: Value) -> Result<ToolOutput, ToolError> {
        self.for_run(ctx)?.execute(ctx, args).await
    }
}
