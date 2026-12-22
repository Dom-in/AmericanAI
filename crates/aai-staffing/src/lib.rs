//! AmericanAI staffing: the right model for the right position.
//!
//! * [`Tier`]: the owner rates each model Frontier, Strong, Standard or
//!   Light; everything else is Unrated. [`suggest_tier`] proposes a tier from
//!   verifiable signals only (measured reviews, catalogue capabilities, the
//!   owner's own family hints), labelled "suggested from: ...".
//! * [`Requirements`]: what each [`Position`] needs (minimum tier, tools,
//!   structured output, context window), owner-editable above fixed floors.
//! * [`eligible`] / [`EligibilityPolicy`]: may this employee use this model?
//!   Pure, deterministic, outside any model. Unrated models never fill a boss
//!   position without an audited per-employee [`UnratedOverride`]. When
//!   nothing eligible is left the answer is "wait and ask the owner", never a
//!   downgrade ([`RouteDecision::WaitForOwner`]).
//! * [`propose_chain`]: auto-setup of an ordered fallback chain from what the
//!   owner has connected, spread across providers, with a reason per step.
//!   It never applies itself.
//! * [`Chain`]: the per-employee chain the block editor edits (JSON format in
//!   `CHAIN_FORMAT.md`), validated and stored with versions for undo.
//!
//! * Boss set-up ([`BossAssignment`], [`BossSetupMode`]): a boss proposes a
//!   model and chain for each hire from the owner's [`ConnectedPool`]; code
//!   validates it, and the company setting decides whether it waits for the
//!   owner, applies within the rules, or is off. Only the owner sets a CEO's
//!   chain.
//!
//! Inputs come through [`ModelCatalogue`] and [`ReviewStatsSource`]; see
//! `WIRING.md` for how the router and the app plug in.

mod boss;
mod boss_service;
mod boss_store;
mod chain;
mod chain_store;
mod chains;
mod check;
mod eligibility;
mod error;
mod facts;
mod pool;
mod position;
mod propose;
mod service;
mod sql;
mod store;
mod suggest;
mod tier;

pub use boss::{
    BossAssignment, BossOutcome, BossProposal, BossSetupMode, MAX_BOSS_RETRIES, ProposalStatus,
    boss_authority,
};
pub use boss_service::boss_setup_key;
pub use chain::{
    CHAIN_FORMAT_VERSION, Chain, ChainStep, FailureCondition, MAX_ATTEMPTS, MAX_STEP_ID_LEN,
    MAX_STEPS, MAX_WAIT_SECONDS, ResolvedTarget, StoredChain, TryStep, TryTarget, WaitStep,
};
pub use chains::ModelOption;
pub use check::{
    AccountIndex, AccountInfo, ChainCheck, ChainWarning, EligibilityReport, SaveResult,
    SkippedEmployee, StepEligibility, account_index, check_chain, eligibility_report, resolve,
    validate_chain,
};
pub use eligibility::{
    ADVICE_CODES, Eligibility, EligibilityPolicy, IneligibleReason, PolicySnapshot, RouteDecision,
    StaffingSubject, UnratedOverride, eligible, filter_candidates, only_advice,
};
pub use error::{ChainProblem, StaffingError, StaffingResult};
pub use facts::{
    AvailableModel, Capabilities, CatalogueSnapshot, ModelCatalogue, ModelFacts, ModelKey,
    ModelReviewStats, Price, ProbeFacts, ReviewSnapshot, ReviewStatsSource, Support, facts_by_key,
};
pub use pool::{ConnectedPool, ConnectionKind, ConnectionStatus, PoolEntry};
pub use position::{MAX_CONTEXT_REQUIREMENT, Position, PositionRule, Requirements};
pub use propose::{
    ChainProposal, ExcludedModel, PROPOSAL_END_ID, Preference, ProposalPrefs, propose_chain,
    propose_for_company,
};
pub use service::{
    FAMILY_HINTS_KEY, MAX_TEXT, ModelEligibility, REQUIREMENTS_KEY, SUGGEST_RULES_KEY,
    StaffingService, SuggestionRow, require_company_human, require_installation_human,
};
pub use store::{ActingHuman, StaffingStore, stored_time};
pub use suggest::{FamilyHint, SuggestRules, TierSuggestion, suggest_tier, validate_hints};
pub use tier::{Tier, TierAssignment, TierBook, TierChange};
