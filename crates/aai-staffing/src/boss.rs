//! A boss sets up its hires: the boss (an AI employee) proposes a model and
//! fallback chain for each hire, from the owner's pool. Every proposal is
//! checked in code: authority (who may set up whom) here, then the same chain
//! validation and eligibility as an owner's save. A boss can never go beyond
//! the pool or below a position's minimum tier, never touches a CEO's chain
//! (the owner's alone) and never its own.
//!
//! What happens to a valid proposal depends on the company's
//! [`BossSetupMode`]. Rejected proposals carry reasons the boss can read and
//! act on, up to [`MAX_BOSS_RETRIES`] rejected attempts per hire.

use crate::chain::Chain;
use crate::eligibility::StaffingSubject;
use crate::position::Position;
use aai_core::id::{CompanyId, EmployeeId};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// Rejected proposals per hire before the boss must wait for the owner.
pub const MAX_BOSS_RETRIES: u32 = 3;

/// Company setting "Boss sets up models and fallbacks".
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BossSetupMode {
    /// Valid proposals wait for the owner's approval.
    #[default]
    AskMe,
    /// Valid proposals are applied at once and recorded; the owner can
    /// change the chain any time.
    AutoWithinRules,
    /// Bosses do not set up models; the owner does.
    Off,
}

impl BossSetupMode {
    pub fn as_str(self) -> &'static str {
        match self {
            BossSetupMode::AskMe => "ask_me",
            BossSetupMode::AutoWithinRules => "auto_within_rules",
            BossSetupMode::Off => "off",
        }
    }
}

/// What a boss submits for one hire (e.g. from a tool call).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BossAssignment {
    pub hire_id: EmployeeId,
    /// The hire's chain; its first `try` block is the hire's model.
    pub chain: Chain,
    /// The boss's explanation, shown to the owner.
    #[serde(default)]
    pub reason: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProposalStatus {
    /// Waiting for the owner (ask me).
    Pending,
    /// Applied automatically (auto within rules).
    Applied,
    /// The owner approved it and it was saved.
    Approved,
    /// The owner declined it.
    Declined,
    /// It failed the checks; `problems` says why.
    Rejected,
    /// A newer proposal for the same hire replaced it while pending.
    Superseded,
}

impl ProposalStatus {
    pub const ALL: [ProposalStatus; 6] = [
        ProposalStatus::Pending,
        ProposalStatus::Applied,
        ProposalStatus::Approved,
        ProposalStatus::Declined,
        ProposalStatus::Rejected,
        ProposalStatus::Superseded,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            ProposalStatus::Pending => "pending",
            ProposalStatus::Applied => "applied",
            ProposalStatus::Approved => "approved",
            ProposalStatus::Declined => "declined",
            ProposalStatus::Rejected => "rejected",
            ProposalStatus::Superseded => "superseded",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|p| p.as_str() == s)
    }
}

/// A recorded boss proposal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BossProposal {
    pub id: String,
    pub company_id: CompanyId,
    pub boss_id: EmployeeId,
    pub hire_id: EmployeeId,
    pub chain: Chain,
    pub reason: String,
    pub status: ProposalStatus,
    /// Why it was rejected, in plain language.
    pub problems: Vec<String>,
    /// The chain version written, when applied or approved.
    pub chain_version: Option<i64>,
    pub created_at: DateTime<Utc>,
    /// User id of the owner, or `employee:<boss id>` when applied automatically.
    pub decided_by: Option<String>,
    pub decided_at: Option<DateTime<Utc>>,
    pub decision_note: Option<String>,
}

/// The answer the boss gets. JSON: `{"outcome": "...", ...}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum BossOutcome {
    /// Saved as the hire's chain (auto within rules).
    Applied { proposal_id: String, version: i64 },
    /// Waiting for the owner (ask me).
    Pending { proposal_id: String },
    /// Not accepted. Fix the problems and propose again.
    Rejected {
        proposal_id: String,
        problems: Vec<String>,
        retries_left: u32,
    },
    /// Too many rejected attempts for this hire: ask the owner.
    RetryLimitReached { message: String },
    /// The company does not let bosses set up models.
    Off { message: String },
}

/// May `boss` set up `hire`? Pure. Returns every reason it may not.
pub fn boss_authority(boss: &StaffingSubject, hire: &StaffingSubject) -> Vec<String> {
    let mut out = Vec::new();
    if !boss.position.is_boss() {
        out.push(format!(
            "{} is not a boss and cannot set up anyone's models",
            boss.name
        ));
    }
    if boss.company_id != hire.company_id {
        out.push(format!("{} works for another company", hire.name));
    }
    if boss.employee_id == hire.employee_id {
        out.push("a boss's own models and fallbacks are set by the owner only".into());
    } else if hire.position == Position::Ceo {
        out.push("the CEO's models and fallbacks are set by the owner only".into());
    } else if boss.position.rank() <= hire.position.rank() {
        out.push(format!(
            "a {} cannot set up a {}: only someone senior may",
            boss.position, hire.position
        ));
    }
    out
}
