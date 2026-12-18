//! AmericanAI workforce orchestration.
//!
//! Domain crates do not depend on each other. This crate is where they meet:
//! it implements the runtime's `ModelClient` over the router and gateway, and
//! connects tasks to agent runs, under the tool grants built in [`permissions_for`]
//! over the registry assembled by [`register_workforce_tools`].

mod company_git;
mod dispatch;
mod models;
mod org;
mod tools;
mod toolset;
mod worker;

pub use company_git::{CompanyGit, WORKTREES_DIR};
pub use dispatch::{Dispatcher, EmployeeDirectory, RunPreparer, WorkOutcome, WorkerProfile};
pub use models::{
    AgentModelPolicy, DEFAULT_FALLBACK_ORDER_KEY, FallbackEntry, RetryConfig, RoutedModels,
    default_fallback_order, set_default_fallback_order,
};
pub use org::{OrgStaff, model_policy};
pub use tools::{
    BASELINE_PERMISSIONS, RegistryTools, company_workspace, permissions_for, tool_output,
    unbacked_tools, unbacked_tools_in,
};
pub use toolset::{WorkforceToolServices, register_workforce_tools};
pub use worker::{PassReport, Worker, WorkerConfig};
