//! AmericanAI workforce orchestration.
//!
//! Domain crates do not depend on each other. This crate is where they meet:
//! it implements the runtime's `ModelClient` over the router and gateway, and
//! connects tasks to agent runs.

mod dispatch;
mod models;
mod org;
mod tools;
mod worker;

pub use dispatch::{Dispatcher, EmployeeDirectory, RunPreparer, WorkOutcome, WorkerProfile};
pub use worker::{PassReport, Worker, WorkerConfig};
pub use tools::{RegistryTools, permissions_for, unbacked_tools};
pub use org::{OrgStaff, model_policy};
pub use models::{AgentModelPolicy, DEFAULT_FALLBACK_ORDER_KEY, FallbackEntry, RetryConfig, RoutedModels, default_fallback_order, set_default_fallback_order};
