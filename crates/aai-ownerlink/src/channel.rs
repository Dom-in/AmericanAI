//! The generic owner-channel abstraction.
//!
//! A channel is only a transport: it sends plain messages with buttons,
//! long-polls for inbound events and acknowledges button presses. Every
//! security rule (one paired sender, single-use tokens bound to one approval,
//! no critical approvals off-desk, /stop, rate limits, audit) lives in
//! [`crate::OwnerLink`], so a new channel (the AmericanAI phone app) inherits
//! them by implementing these two traits.

use crate::error::ChannelError;
use crate::model::ChannelKind;
use async_trait::async_trait;
use std::sync::Arc;

/// Where to send: the paired sender's address on the channel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeerAddress {
    pub chat_id: String,
}

/// A button carrying opaque data (an approval token).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Button {
    pub label: String,
    pub data: String,
}

/// A plain-text message. Channels must send it WITHOUT any markup parsing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutboundMessage {
    pub text: String,
    pub buttons: Vec<Button>,
}

/// The channel's id for a message we sent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MessageRef(pub String);

/// Who sent an inbound event, as the channel reports it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SenderIdentity {
    pub chat_id: String,
    pub user_id: String,
    /// A one-to-one chat (Telegram `chat.type == "private"`). Pairing needs one.
    pub private_chat: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InboundKind {
    Text(String),
    /// A press on a button of a message we sent.
    Button {
        /// Needed to acknowledge the press.
        event_id: String,
        data: String,
        /// The message the button belongs to.
        message: Option<MessageRef>,
    },
    /// Anything else (photos, edits, joins): ignored.
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InboundEvent {
    /// Monotonic cursor (Telegram `update_id`).
    pub cursor: i64,
    pub sender: SenderIdentity,
    pub kind: InboundKind,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PollBatch {
    pub events: Vec<InboundEvent>,
    /// Cursor to poll from next (past every update seen, including ones
    /// that produced no event). `None` when nothing new arrived.
    pub next_cursor: Option<i64>,
}

/// A connected channel. Implementations must not log or return the credential.
#[async_trait]
pub trait OwnerChannel: Send + Sync {
    /// Check the credential (Telegram `getMe`).
    async fn verify(&self) -> Result<(), ChannelError>;
    /// Long-poll for events at or after `cursor` (Telegram `offset`: passing
    /// it confirms every earlier update), waiting up to `timeout_secs`.
    async fn poll(&self, cursor: Option<i64>, timeout_secs: u64)
    -> Result<PollBatch, ChannelError>;
    async fn send(
        &self,
        to: &PeerAddress,
        msg: &OutboundMessage,
    ) -> Result<MessageRef, ChannelError>;
    /// Acknowledge a button press with a short notice.
    async fn answer_button(&self, event_id: &str, text: &str) -> Result<(), ChannelError>;
}

/// Builds a connected channel from its credential.
pub trait ChannelFactory: Send + Sync {
    fn kind(&self) -> ChannelKind;
    fn connect(&self, secret: &str) -> Result<Arc<dyn OwnerChannel>, ChannelError>;
}
