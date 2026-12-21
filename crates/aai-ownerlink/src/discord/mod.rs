//! The owner's Discord bot: talk to the employees from a direct message with
//! the bot, or from chosen server channels by mentioning it.
//!
//! Official bot API only (<https://docs.discord.com/developers>), never a
//! user account. Messages arrive over the Gateway, an outgoing WebSocket
//! connection, so this PC opens no port.
//!
//! **Who is heard.** Only people the owner listed by numeric user id at the
//! desk *and* who sent the one-time code from a direct message. Everybody
//! else gets no answer, and neither do bots, webhooks and system messages.
//! Names are never compared: anyone can take a name.
//!
//! **What a message can do.** [`parse`](command::parse) turns it into one of
//! a closed set of commands, which the app runs through [`ChatCommands`] as
//! the owner with a session limited to those. No text is run as a program.
//!
//! **Approvals** ([`approvals`]) are off by default. The owner may let ONE
//! confirmed account decide held actions in its direct messages, with a
//! one-time code per message, under the owner link's rules for a paired
//! phone. No other account and no server channel ever decides one.
//!
//! **Each message acts at most once.** Discord ids only grow, so the newest
//! id acted on is kept per conversation, and anything at or below it is a
//! repeat, also after a restart ([`inbound`]).
//!
//! The pairing code, credential store, limits for strangers, events, pause
//! and emergency stop are the ones of [`crate::OwnerLink`].

mod approvals;
mod command;
mod gateway;
mod inbound;
mod link;
mod outbound;
mod rest;
mod runner;
mod store;
mod wire;
mod ws;

pub use command::{ChatCommand, HELP, HELP_APPROVALS};
pub use gateway::intents;
pub use link::{DiscordLink, DiscordStatus};
pub use outbound::{CHANNEL_NOTE, MAX_PART};
pub use rest::{DiscordFactory, looks_like_discord_token};
pub use runner::{DiscordHandle, spawn};
pub use store::{Ask, Bot, Channel, Person};

use async_trait::async_trait;

/// The account a command came from. It is paired and listed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatCaller {
    pub user_id: String,
    /// Salted digest, for the audit trail.
    pub sender_hash: String,
    /// The employee plain text goes to: the one asked last.
    pub talking_to: Option<String>,
}

/// What the app did with a command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChatReply {
    Text(String),
    /// A message went to an employee. The answer follows through
    /// [`DiscordLink::answer`].
    Asked {
        text: String,
        /// The message in the app's chat.
        message_id: String,
        employee_id: String,
    },
}

/// Runs a command in the app. The caller is known to be paired; the app
/// still checks the lock, the emergency stop and the permission.
#[async_trait]
pub trait ChatCommands: Send + Sync {
    async fn run(&self, caller: &ChatCaller, command: ChatCommand) -> ChatReply;
}

/// A Discord id: up to 64 bits, sent as digits
/// (<https://docs.discord.com/developers/reference#snowflakes>).
pub fn parse_id(raw: &str) -> Option<i64> {
    let digits = (15..=19).contains(&raw.len()) && raw.bytes().all(|b| b.is_ascii_digit());
    digits
        .then(|| raw.parse::<i64>().ok())
        .flatten()
        .filter(|n| *n > 0)
}

/// When Discord made an id, in Unix milliseconds.
pub(crate) fn id_millis(id: i64) -> i64 {
    (id >> 22) + 1_420_070_400_000
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_digits_only() {
        assert_eq!(parse_id("175928847299117063"), Some(175928847299117063));
        for bad in [
            "",
            "dom",
            "12",
            "-175928847299117063",
            "175928847299117063/x",
            "99999999999999999999",
        ] {
            assert_eq!(parse_id(bad), None, "{bad}");
        }
        // The example in Discord's documentation.
        assert_eq!(id_millis(175928847299117063), 1462015105796);
    }
}
