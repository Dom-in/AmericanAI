//! AmericanAI owner link: one optional owner channel for approvals, notices
//! and the emergency stop from a phone.
//!
//! * **Off by default.** Nothing is stored and no request is made until the
//!   owner enables a channel at the desk. Disabling deletes the credential.
//! * **Generic.** [`OwnerChannel`] is the transport; [`OwnerLink`] holds every
//!   security rule, so Telegram ([`channels::telegram`]) and the future
//!   AmericanAI phone app share them:
//!   - exactly ONE paired sender; everyone else is ignored silently and logged;
//!   - pairing with a one-time 8-character code valid for 10 minutes;
//!   - decisions only via single-use, expiring button tokens bound to one
//!     approval and the message they were sent on; free text never approves;
//!   - Critical or destructive actions cannot be approved off the desk;
//!   - "/stop" engages the emergency stop, which only the desk can release;
//!   - outbound per-minute cap and the server's `retry_after` honoured;
//!   - unpaired senders are rate limited, their events capped, and each
//!     gets only a few pairing guesses.
//! * **Discord** ([`discord`]) is a conversation with the employees. It
//!   shares the pairing codes, credential store, limits, stranger guard,
//!   events and emergency stop above. It decides approvals only for the one
//!   account the owner chose at the desk, by the rules above, with a typed
//!   one-time code in place of a button.
//! * **App seams.** [`DecisionSink`], [`EmergencyStop`] and [`AuditSink`] are
//!   implemented by the app. See `WIRING.md`.

pub mod channel;
pub mod channels;
pub mod crypto;
pub mod discord;
pub mod error;
pub mod hooks;
mod link;
pub mod model;
mod ratelimit;
pub mod runner;
pub mod store;
mod strangers;
pub mod text;

pub use channel::{
    Button, ChannelFactory, InboundEvent, InboundKind, MessageRef, OutboundMessage, OwnerChannel,
    PeerAddress, PollBatch, SenderIdentity,
};
pub use channels::telegram::{TelegramFactory, looks_like_bot_token};
pub use error::{ChannelError, LinkError, LinkResult};
pub use hooks::{AuditSink, DecisionOutcome, DecisionSink, EmergencyStop, Hooks, StopReport};
pub use link::{LOCKED_REPLY, LinkConfig, OwnerLink, Reminder, Resend, integration_info};
pub use model::{
    ApprovalNotice, ChannelDecision, ChannelKind, IntegrationStatus, LinkEvent, Notice,
    PairingCode, PhoneVerdict, StatusView, StopRequest, phone_may_approve,
};
pub use runner::{RunnerHandle, spawn};
