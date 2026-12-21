//! AmericanAI Intelligent Model Router.
//!
//! The gateway sends one request through one account. This crate decides
//! *which* account and model should serve a request, and keeps the task moving
//! when that choice fails: a rate-limited, exhausted or unreachable account is
//! transparently replaced by the next best candidate. Because a
//! [`aai_gateway::ChatRequest`] is provider-neutral, re-sending it elsewhere
//! preserves the whole conversation by construction.
//!
//! Module map (each has one responsibility):
//!
//! * [`request`]  - what the caller asks for: the chat request plus routing intent.
//! * [`selection`] / [`scoring`] - pure, I/O-free candidate filtering and ranking
//!   over a [`selection::Snapshot`]; every decision carries a breakdown so the
//!   UI can show *why* a model was chosen or excluded.
//! * [`context`]  - pure context-window fitting that never drops the instructions.
//! * [`stats`]    - measured performance per (account, model, task kind).
//! * [`policy`]   - named, serialisable routing presets and user-defined policies.
//! * [`router`]   - the service: snapshot, select, execute with retry/fallback.
//! * [`fallback`] - same-model account rotation, per-employee fallback chains,
//!   cooldowns and automatic switch-back to the preferred model.
//! * [`clock`]    - injectable time and sleeping so behaviour is testable.
//!
//! Nothing in this crate ranks real model names or assumes prices: quality
//! tiers come from user overrides, prices from the registry, and speed and
//! reliability from measurements.

pub mod clock;
pub mod context;
pub mod cost_ceiling;
pub mod error;
pub mod fallback;
pub mod policy;
pub mod request;
pub mod router;
pub mod scoring;
pub mod selection;
pub mod stats;

pub use clock::{Clock, ManualClock, Sleeper, SystemClock, TokioSleeper};
pub use context::{FitError, FitOptions, FittedRequest, fit_request};
pub use error::{ExhaustedReason, RouterError};
pub use fallback::{
    Breaker, BreakerConfig, CandidateFilter, ChainEntry, Choice, CostCatalog, Eligibility,
    FailureKind, FailureReport, FallbackChain, FallbackDecision, FallbackState, NoEligibleOption,
    OptionsExhausted,
};
pub use policy::{PolicyStore, RoutingPolicy};
pub use request::{
    Capability, Complexity, ModelPreferences, ModelRef, Objective, Requirements, RoutingRequest,
};
pub use router::{
    Attempt, AttemptOutcome, RoutedResponse, RoutedStream, Router, RouterConfig,
    RoutingExplanation, StopSignal,
};
pub use scoring::{ScoreBreakdown, ScoringWeights};
pub use selection::{
    Candidate, Exclusion, ExclusionReason, NoRoute, Selection, SelectionConfig, Snapshot,
    select_candidates,
};
pub use stats::{ModelStats, RequestOutcome, StatsRepo};
