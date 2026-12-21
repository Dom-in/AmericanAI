//! Budgets that stop spending.
//!
//! Caps per company and per employee, monthly and optionally daily, in money
//! (integer minor units plus an ISO currency) and/or tokens. [`BudgetGate`]
//! is called before every model call:
//!
//! - under 80% of every cap: [`Decision::Allow`];
//! - 80% or more: [`Decision::Warn`];
//! - at the cap, or when this call would pass it: [`Decision::Block`] for
//!   unattended work of the scope over its cap. The owner's own chat
//!   ([`Origin::Owner`]) is never blocked, only warned.
//!
//! A money cap cannot be checked while some cost is unknown (a model without
//! a price). Such *unpriced* usage blocks unattended work by default; a
//! company can allow it ([`BudgetGate::set_allow_unpriced`]).
//!
//! Spend is read from `model_usage`, which `aai-gateway` writes for every
//! request it makes, and from what external agent CLIs reported: one
//! `ext_run_usage` row per task launch and one `chat_replies` row per chat
//! answer (their reported tokens; their cost is always unknown).
//! This crate never estimates or fills in a cost. Runs in
//! progress hold budget with [`BudgetGate::reserve`] and release it with
//! [`BudgetGate::settle`].
//!
//! On top of the caps, a company can set an amount at which each task stops
//! and asks the owner once ([`BudgetGate::set_check_in_amount`]); off by
//! default.
//!
//! When known spend reaches 70% and then 85% of a money cap, a
//! [`SpendWarning`] is told once per threshold and period
//! ([`BudgetGate::spend_warnings`], [`BudgetGate::spend_warnings_to_notify`]).
//!
//! When unattended work is warned or stopped, an [`Incident`] is recorded
//! once per cap and period. A person resolves it (raise and resume, keep
//! paused, dismiss). Every budget change takes an `aai_security::Actor` and
//! refuses anything but a verified human; changes that let more be spent need
//! the owner role. Results carry [`AuditData`] for the caller to write to the
//! audit log.
//!
//! See `README.md` for where to wire the gate in.

mod admin;
mod authority;
mod check_in;
mod error;
mod evaluate;
mod gate;
mod incidents;
mod model;
mod money;
mod period;
mod reservations;
mod spend;
mod spend_warning;
mod store;

pub use admin::{CapChange, CapRemoval, Resolved};
pub use check_in::{CheckInAnswer, CheckInAnswered, SpendCheckIn};
pub use error::{BudgetError, BudgetResult};
pub use evaluate::WARN_PCT;
pub use gate::{BudgetGate, Clock, MAX_RESERVATION_TTL_HOURS, ReserveRequest, Reserved};
pub use model::{
    AuditData, BlockReason, Cap, CapId, CapReading, Decision, Incident, IncidentId, IncidentKind,
    IncidentRef, Origin, ReservationId, Resolution, ResolutionKind, Scope,
};
pub use money::{
    Currency, Estimate, Limit, Metric, Money, RECORDED_CURRENCY, format_micros, usd_to_micros,
};
pub use period::{Period, Span};
pub use reservations::{Reservation, Settlement};
pub use spend_warning::{SPEND_WARN_PCTS, SpendWarning};
