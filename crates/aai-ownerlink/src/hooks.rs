//! What the app implements. The owner link decides WHETHER a phone message
//! counts; the app decides what it does, through these traits.

use crate::model::{ChannelDecision, LinkEvent, StopRequest};
use async_trait::async_trait;
use std::sync::Arc;

/// Result of applying a phone decision in the app.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DecisionOutcome {
    Applied,
    /// Someone decided first (usually at the desk).
    AlreadyDecided,
    /// The app's security check refused it. The reason is audited, never sent to the phone.
    Refused(String),
    /// The desktop app is locked: no approval or denial is applied from the
    /// phone until the owner unlocks it at the desk. `/stop` still works.
    Locked,
}

/// Applies a verified phone decision. The app turns it into a human
/// `Actor` with channel=telegram, runs `SecurityService::decide_approval`
/// and applies the result to the domain store (see WIRING.md).
#[async_trait]
pub trait DecisionSink: Send + Sync {
    async fn decide(&self, decision: &ChannelDecision) -> DecisionOutcome;
}

/// Engages the emergency stop. Releasing it is a desk-only command and is
/// deliberately not part of this trait.
#[async_trait]
pub trait EmergencyStop: Send + Sync {
    /// Must stop everything even when nothing can be written, and say
    /// truthfully whether the stop was saved.
    async fn engage(&self, request: &StopRequest) -> StopReport;
}

/// What a phone stop did. Everything is stopped in any case.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StopReport {
    /// False: the stop holds now but may not survive a restart of the app.
    pub saved: bool,
}

/// Mirrors link events into the app's audit trail.
#[async_trait]
pub trait AuditSink: Send + Sync {
    async fn record(&self, event: &LinkEvent);
}

/// The app's implementations, bundled.
#[derive(Clone)]
pub struct Hooks {
    pub decisions: Arc<dyn DecisionSink>,
    pub stop: Arc<dyn EmergencyStop>,
    pub audit: Arc<dyn AuditSink>,
}
