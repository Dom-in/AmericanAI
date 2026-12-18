//! AmericanAI main assistant.
//!
//! The owner talks to one assistant. It works out what the owner wants and
//! routes it: a task for a company's lead, a question to a company, or a
//! planning objective for a company's CEO. It says plainly what it did
//! ("Sent to Acme: ... I'll tell you when it's done"), follows the work, and
//! reports back in the same conversation when it finishes, fails, needs the
//! owner, or a plan is ready for approval. It never does the work itself;
//! questions about how things stand are answered from the records.
//!
//! * [`action`] - the five tools offered to the model and their validation
//!   outside the model (company must exist and be unambiguous, no other
//!   tools, nothing owner-only such as approvals, permissions, deletions or
//!   the emergency stop).
//! * [`prompt`] - the system prompt; records and earlier messages are fenced
//!   as untrusted data.
//! * [`Assistant`] - turns, delegation, proposals, the pause switch.
//! * follow-up (`follow_up_once`, `spawn_follower`) - durable following of
//!   delegated work and the reports.
//! * state answers (`answer`, `today`) - built from real data only.
//! * [`planning`] - the [`PlanningDesk`] the assistant starts plans through.
//!
//! Limits: one delegation per owner message (several become a proposal the
//! owner confirms), a per-minute cap on owner messages, an hourly cap on
//! delegations beyond which they are only proposed, and the "pause
//! automatic" switch, under which every delegation is only proposed.

pub mod action;
mod follow;
pub mod model;
pub mod planning;
pub mod prompt;
mod service;
mod state;
mod store;

pub use action::{CompanyMatch, CompanyRef, Decision, Delegate, StateQuery};
pub use model::{
    AssistantMessage, AssistantMessageId, Conversation, ConversationId, Delegation, DelegationId,
    DelegationKind, DelegationOutcome, DelegationView, Link, LinkKind, MessageKind, Proposal,
    ProposalId, ProposalReason, ProposalStatus, Role, Today, TodayItem, TurnAction, TurnOutcome,
};
pub use planning::{PlanBrief, PlannerDesk, PlanningDesk};
pub use service::{
    Assistant, AssistantBuilder, AssistantConfig, Clock, MAX_OWNER_TEXT, PAUSED_SETTING,
};
