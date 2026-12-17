//! AmericanAI workforce orchestration.
//!
//! Domain crates do not depend on each other. This crate is where they meet:
//! it implements the runtime's `ModelClient` over the router and gateway, and
//! (as the other subsystems land) connects runs to employees, tasks and tools.

mod models;

pub use models::{AgentModelPolicy, FallbackEntry, RetryConfig, RoutedModels};
