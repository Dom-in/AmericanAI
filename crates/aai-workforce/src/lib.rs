//! AmericanAI workforce orchestration.
//!
//! Domain crates do not depend on each other. This crate is where they meet:
//! it implements the runtime's `ModelClient` over the router and gateway, and
//! connects tasks to agent runs.

mod dispatch;
mod models;

pub use dispatch::{Dispatcher, EmployeeDirectory, WorkOutcome, WorkerProfile};
pub use models::{AgentModelPolicy, FallbackEntry, RetryConfig, RoutedModels};
