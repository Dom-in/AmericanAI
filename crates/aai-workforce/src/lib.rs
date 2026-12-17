//! AmericanAI workforce orchestration.
//!
//! Domain crates do not depend on each other. This crate is where they meet:
//! it implements the runtime's `ModelClient` over the router and gateway, and
//! connects tasks to agent runs.

mod dispatch;
mod models;
mod org;
mod tools;

pub use dispatch::{Dispatcher, EmployeeDirectory, RunPreparer, WorkOutcome, WorkerProfile};
pub use tools::{RegistryTools, permissions_for};
pub use org::OrgStaff;
pub use models::{AgentModelPolicy, FallbackEntry, RetryConfig, RoutedModels};
