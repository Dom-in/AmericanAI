//! AmericanAI core primitives.
//!
//! This crate has no knowledge of AI providers, storage, or UI. It defines the
//! vocabulary every other subsystem shares: strongly typed identifiers, the
//! error type, the in-process event bus and the permission/approval model.

pub mod effort;
pub mod error;
pub mod event;
pub mod id;
pub mod nethost;
pub mod policy;
pub mod refusal;

pub use error::{CoreError, CoreResult};
pub use event::{Event, EventBus, EventKind};
pub use policy::{ApprovalDecision, ApprovalPolicy, OverlapMode, RiskLevel};
pub use refusal::{Refusal, RefusalCode};

/// Current UTC timestamp. Centralised so tests and future clock injection have one seam.
pub fn now() -> chrono::DateTime<chrono::Utc> {
    chrono::Utc::now()
}
