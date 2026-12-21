//! Universal failover that keeps an employee on the option the owner chose.
//!
//! * **Chains across providers.** The owner orders options per employee
//!   (or supplies them from outside, e.g. a staffing policy) plus a global
//!   default chain: e.g. Claude, then OpenAI, then Gemini, then DeepSeek, then
//!   any other configured account, then a local model as the last resort.
//!   Each step may carry rules: which failure kinds move on, how many
//!   attempts, which back-off ([`StepRules`], [`after_failure`]).
//! * **Rotate accounts before changing model.** Another eligible account of
//!   the same provider serving the same model is tried first. Eligibility is
//!   the router's own: connected API accounts, enabled, within their spend
//!   limit, not resting. A ChatGPT plan connected with OpenAI's official
//!   sign-in is an account of its own kind: at most one is in use, and it and
//!   an OpenAI API key never replace each other unless the chain names both.
//! * **Failure kinds** ([`FailureKind`]) refine the gateway's classes without
//!   changing the gateway: rate limit, usage limit, rejected credentials,
//!   outage, network failure, model unavailable, context too long, invalid
//!   request; each is treated differently (see [`breaker`]).
//! * **Circuit breakers** per model-on-account, account and provider: closed,
//!   open, half-open with a bounded number of real trial requests. Nothing is
//!   retried endlessly; when nothing is left, [`OptionsExhausted`] lists each
//!   option and why it is out.
//! * **Right model for the position.** Every option passes a
//!   [`CandidateFilter`]; if it refuses all usable options the answer is
//!   [`NoEligibleOption`] ("waiting for the owner"), never a weaker model.
//! * **Cost-aware** among equally suitable options: local, then free, then
//!   cheapest known price; unknown is never free ([`CostCatalog`] hook).
//! * **Switch back by itself.** The preferred step is always tried first; it
//!   is unavailable only while a breaker or the gateway's account health says
//!   so. No synthetic probe is sent: when a breaker half-opens, the next real
//!   turn is the trial, and its success ends the fallback.
//!
//! Every switch is published as a `ModelFallback` event ("switched from X to
//! Y because Z"). Progress is not this module's concern: the runtime's
//! handover report carries the conversation, tool calls and task state over.

pub mod breaker;
mod breaker_store;
mod chain;
mod cost;
mod failure;
mod filter;
mod plan;
mod reporting;
mod service;
mod state_store;
mod steps;
mod work_choice;

pub use breaker::{Breaker, BreakerConfig, BreakerPhase, BreakerScope};
pub use breaker_store::BreakerStore;
pub use chain::{ChainEntry, ChainTarget, FallbackChain};
pub use cost::{CostCatalog, CostClass, CostFacts, cost_class, order_by_cost};
pub use failure::{FailureKind, FailureReport};
pub use filter::{AllowAll, CandidateFilter, Eligibility};
pub use plan::{
    Choice, ChoiceSource, NoEligibleOption, OptionsExhausted, PlanError, PlanInput, choose,
    prefer_same_model,
};
pub use service::{DEFAULT_CHAIN_KEY, FallbackDecision};
pub use state_store::{FallbackState, StateChange, StateStore};
pub use steps::{StepAction, StepDefaults, StepRules, after_failure};
pub use work_choice::{WorkChoice, costs_no_more};

#[cfg(test)]
pub(crate) mod test_db;
