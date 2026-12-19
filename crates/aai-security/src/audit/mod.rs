//! The tamper-evident audit trail.
//!
//! * [`AuditLog::record`] appends one redacted, hash-chained, MACed row.
//! * [`AuditLog::verify_chain`] walks the chain and reports the first break.
//! * [`AuditLog::query`], [`AuditLog::export_json`], [`AuditLog::export_csv`]
//!   read it for the UI.
//! * [`AuditLog::seal_segment`] / [`AuditLog::prune_segment`] are the only way
//!   rows ever leave the table (retention by sealed archive segments).
//! * [`events::spawn_event_recorder`] copies security-relevant bus events in.
//!
//! See `chain.rs` for the exact construction and the README for the threat model.

mod archive;
mod chain;
pub mod events;
mod export;
mod log;
mod query;

pub use archive::{SealedSegment, SegmentInfo, verify_segment_export};
pub use chain::{GENESIS_HASH, RawRow};
pub use log::{
    AnchorStatus, AuditLog, BreakKind, ChainBreak, ChainReport, GAP_ACTION, LostEntry,
    TAMPER_ACTION,
};
pub use query::{AuditPage, AuditQuery};

#[cfg(test)]
pub(crate) use log::ROW_COLS as ROW_COLS_FOR_TESTS;

use crate::actor::{Actor, ActorRef};
use crate::authz::{Action, Resource};
use crate::ids::AuditId;
use aai_core::RiskLevel;
use aai_core::id::{CompanyId, RunId, TaskId};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// What happened to the attempted action.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuditOutcome {
    /// Permitted (and, unless a later `failed` entry says otherwise, carried out).
    Allowed,
    /// Refused by a rule: permission, scope, approval or re-authentication.
    Denied,
    /// Permitted but did not complete, or an attempt that failed (wrong password).
    Failed,
}

impl AuditOutcome {
    pub fn as_str(self) -> &'static str {
        match self {
            AuditOutcome::Allowed => "allowed",
            AuditOutcome::Denied => "denied",
            AuditOutcome::Failed => "failed",
        }
    }

    pub(crate) fn parse(s: &str) -> Option<Self> {
        [
            AuditOutcome::Allowed,
            AuditOutcome::Denied,
            AuditOutcome::Failed,
        ]
        .into_iter()
        .find(|o| o.as_str() == s)
    }
}

pub(crate) fn risk_str(r: RiskLevel) -> &'static str {
    match r {
        RiskLevel::Low => "low",
        RiskLevel::Medium => "medium",
        RiskLevel::High => "high",
        RiskLevel::Critical => "critical",
    }
}

pub(crate) fn parse_risk(s: &str) -> Option<RiskLevel> {
    [
        RiskLevel::Low,
        RiskLevel::Medium,
        RiskLevel::High,
        RiskLevel::Critical,
    ]
    .into_iter()
    .find(|r| risk_str(*r) == s)
}

/// Something to record. Build with [`AuditEntry::new`] or [`AuditEntry::custom`]
/// and the `with_*` methods.
///
/// `reason` and `details` are redacted before they are written; callers do
/// not need to (and must not rely on having to) clean them first.
#[derive(Debug, Clone, PartialEq)]
pub struct AuditEntry {
    pub actor: ActorRef,
    /// Dotted action name, e.g. `policy.change` or another crate's `tool.invoke`.
    pub action: String,
    pub resource_kind: String,
    pub resource_id: Option<String>,
    pub outcome: AuditOutcome,
    pub risk: Option<RiskLevel>,
    pub reason: Option<String>,
    pub company_id: Option<CompanyId>,
    pub task_id: Option<TaskId>,
    pub run_id: Option<RunId>,
    pub details: Value,
}

impl AuditEntry {
    /// An entry for one of this crate's [`Action`]s. Risk and company are
    /// taken from the action and the resource.
    pub fn new(actor: &Actor, action: Action, resource: &Resource, outcome: AuditOutcome) -> Self {
        Self {
            actor: actor.to_ref(),
            action: action.as_str().to_string(),
            resource_kind: resource.kind().to_string(),
            resource_id: resource.id(),
            outcome,
            risk: Some(action.risk()),
            reason: None,
            company_id: resource.company(),
            task_id: match resource {
                Resource::Task { task, .. } => *task,
                _ => None,
            },
            run_id: match resource {
                Resource::Run { run, .. } => *run,
                _ => None,
            },
            details: Value::Null,
        }
    }

    /// An entry for an action defined elsewhere (tools, bridge, backup ...).
    pub fn custom(
        actor: impl Into<ActorRef>,
        action: impl Into<String>,
        resource_kind: impl Into<String>,
        outcome: AuditOutcome,
    ) -> Self {
        Self {
            actor: actor.into(),
            action: action.into(),
            resource_kind: resource_kind.into(),
            resource_id: None,
            outcome,
            risk: None,
            reason: None,
            company_id: None,
            task_id: None,
            run_id: None,
            details: Value::Null,
        }
    }

    pub fn with_resource_id(mut self, id: impl Into<String>) -> Self {
        self.resource_id = Some(id.into());
        self
    }
    pub fn with_risk(mut self, risk: RiskLevel) -> Self {
        self.risk = Some(risk);
        self
    }
    pub fn with_reason(mut self, reason: impl Into<String>) -> Self {
        self.reason = Some(reason.into());
        self
    }
    pub fn with_company(mut self, company: CompanyId) -> Self {
        self.company_id = Some(company);
        self
    }
    pub fn with_task(mut self, task: TaskId) -> Self {
        self.task_id = Some(task);
        self
    }
    pub fn with_run(mut self, run: RunId) -> Self {
        self.run_id = Some(run);
        self
    }
    pub fn with_details(mut self, details: Value) -> Self {
        self.details = details;
        self
    }
}

/// A stored row of the audit trail.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AuditRecord {
    /// Position in the chain: 1, 2, 3, ... with no gaps.
    pub seq: i64,
    pub id: AuditId,
    pub at: DateTime<Utc>,
    pub actor: ActorRef,
    pub action: String,
    pub resource_kind: String,
    pub resource_id: Option<String>,
    pub outcome: AuditOutcome,
    pub risk: Option<RiskLevel>,
    pub reason: Option<String>,
    pub company_id: Option<String>,
    pub task_id: Option<String>,
    pub run_id: Option<String>,
    pub details: Value,
    /// Hash of the previous row (hex), or [`GENESIS_HASH`] for the first.
    pub prev_hash: String,
    /// SHA-256 over this row's content and `prev_hash` (hex).
    pub hash: String,
    /// First 8 bytes (hex) of SHA-256 of the HMAC key that signed the row.
    pub key_id: String,
    /// HMAC-SHA-256 of `hash` (hex).
    pub mac: String,
}
