//! Owner link tunables and the integrations-list entry.

use crate::model::ChannelKind;

/// Tunables. Defaults follow the brief: 10-minute pairing codes.
#[derive(Debug, Clone)]
pub struct LinkConfig {
    pub pairing_ttl_secs: i64,
    /// How long approval buttons stay valid after the message is sent.
    pub token_ttl_secs: i64,
    pub max_messages_per_minute: usize,
    /// Server-side long-poll wait (Telegram `getUpdates` `timeout`).
    pub poll_timeout_secs: u64,
    /// Wrong codes, across all senders, before the pairing code is burnt.
    pub max_pairing_attempts: i64,
    /// Wrong codes one sender may try per pairing code. Its later guesses
    /// are not checked and do not count against the code.
    pub max_pairing_attempts_per_sender: u32,
    /// Messages a minute one unpaired sender may send before it is ignored
    /// for the rest of that minute.
    pub max_stranger_messages_per_minute: u32,
    /// Events from unpaired senders logged per minute, across all senders.
    pub max_rejected_events_per_minute: u32,
    pub max_send_attempts: i64,
}

impl Default for LinkConfig {
    fn default() -> Self {
        Self {
            pairing_ttl_secs: 600,
            token_ttl_secs: 1800,
            max_messages_per_minute: 20,
            poll_timeout_secs: 25,
            max_pairing_attempts: 10,
            max_pairing_attempts_per_sender: 3,
            max_stranger_messages_per_minute: 5,
            max_rejected_events_per_minute: 10,
            max_send_attempts: 5,
        }
    }
}

/// Integrations-list name and description of a channel.
pub fn integration_info(kind: ChannelKind) -> (&'static str, &'static str) {
    match kind {
        ChannelKind::Telegram => (
            "Telegram phone approvals",
            "Approve or deny held actions, get task and budget notices, and send /stop from your phone through your own Telegram bot. Off until you set it up.",
        ),
        ChannelKind::PhoneApp => (
            "AmericanAI phone app",
            "The upcoming AmericanAI phone app. Not available yet.",
        ),
        ChannelKind::Discord => (
            "Discord bot",
            "Talk to your employees from Discord through your own bot. Off until you set it up.",
        ),
    }
}
