//! Building the registry employees work through: the `aai-tools` builtins
//! (files, shell, cargo, http) plus the `aai-toolkit` families (git, web and
//! research, memory, tasks, messages) whose services the application has.
//!
//! ```ignore
//! let mut registry = ToolRegistry::new(db.pool().clone()).with_events(bus.clone());
//! let mut toolkit = ToolkitServices::new(db.clone());
//! toolkit.memory = Some(memory);
//! toolkit.tasks = Some(tasks);
//! toolkit.comms = Some(comms);
//! toolkit.browser = Some(browser);
//! let git = CompanyGit::new(db.clone(), git_service, git_cli, &workspaces);
//! register_workforce_tools(&mut registry, WorkforceToolServices { builtins: BuiltinConfig::default(), toolkit, git: Some(git) })?;
//! let run_tools = RegistryTools::new(Arc::new(registry), org, &workspaces, emergency_stop);
//! ```
//!
//! Which of these tools an employee may call is decided per run by
//! [`crate::permissions_for`] from its role grants.

use crate::company_git::CompanyGit;
use aai_toolkit::{ToolkitServices, register_toolkit};
use aai_tools::{BuiltinConfig, ToolError, ToolRegistry, register_builtins};

/// Everything [`register_workforce_tools`] registers.
pub struct WorkforceToolServices {
    pub builtins: BuiltinConfig,
    /// Web, memory, task and messaging services (each optional). Its `git`
    /// must be `None`: a single worktree root cannot sit inside every company
    /// workspace, so git is given per company through `git` below.
    pub toolkit: ToolkitServices,
    /// The git family, with worktrees in each company's workspace.
    pub git: Option<CompanyGit>,
}

/// Register the builtins, the toolkit families whose services are present and,
/// with `git`, the per-company git tools. Returns every tool id now in the
/// registry that was not there before, sorted. Fails if `toolkit.git` is set,
/// or if any id is already taken.
pub fn register_workforce_tools(
    registry: &mut ToolRegistry,
    services: WorkforceToolServices,
) -> Result<Vec<String>, ToolError> {
    let WorkforceToolServices {
        builtins,
        toolkit,
        git,
    } = services;
    if toolkit.git.is_some() {
        return Err(ToolError::Registration(
            "ToolkitServices.git would put every company's worktrees under one root outside the company workspaces; pass git as WorkforceToolServices.git (CompanyGit) instead".into(),
        ));
    }
    let before: Vec<String> = registry
        .descriptors()
        .iter()
        .map(|d| d.id.clone())
        .collect();
    register_builtins(registry, builtins)?;
    register_toolkit(registry, toolkit)?;
    if let Some(git) = git {
        git.register(registry)?;
    }
    let mut added: Vec<String> = registry
        .descriptors()
        .iter()
        .map(|d| d.id.clone())
        .filter(|id| !before.contains(id))
        .collect();
    added.sort();
    Ok(added)
}
