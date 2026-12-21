//! The rules for what counts as a command, in this order:
//!
//! 1. typed by a person (`wire::typed`), not a bot, webhook or app;
//! 2. in a direct message, or in a chosen channel of the server it was
//!    chosen in, starting with a mention of the bot;
//! 3. from an account on the list. Others are dropped without an answer
//!    and logged within the limits of `crate::strangers`;
//! 4. from a paired account: a listed one that is not paired can only send
//!    the live pairing code, in a direct message;
//! 5. not seen before ([`DiscordStore::claim`](super::store::DiscordStore));
//! 6. written just now, and not too many at once.
//!
//! The emergency stop skips 6 and is engaged at once, before anything else
//! that waits. Whether the app is locked or stopped is the app's check
//! ([`super::ChatCommands`]).

use super::command::{ChatCommand, HELP, HELP_APPROVALS, parse};
use super::link::DiscordLink;
use super::outbound::Place;
use super::store::{Ask, Conversation, Person};
use super::wire::Typed;
use super::{ChatCaller, ChatReply, id_millis};
use crate::crypto;
use crate::error::LinkResult;
use crate::model::{ChannelKind, StopRequest};
use crate::strangers::Guess;
use chrono::Duration;
use std::sync::PoisonError;

/// A command that waited longer, in an outage, is not carried out: whoever
/// wrote it no longer expects it.
const MAX_AGE_MS: i64 = 10 * 60 * 1000;
/// This PC's clock may be behind Discord's by so much.
const MAX_AHEAD_MS: i64 = 10 * 60 * 1000;
const MAX_PER_MINUTE: usize = 20;

const PAIRED: &str = "Paired. Write **help** to see what I can do.";
const PAIRED_ALREADY: &str = "This account is paired already. Write **help** to see what I can do.";
const STOPPED: &str =
    "The emergency stop is on. All work is halted. Release it in the app on your PC.";
const LATE: &str = "That message reached me late, so I did nothing with it. Please send it again.";
const BUSY: &str = "Too many of your commands are still waiting, so I did nothing with that one. Please send it again in a minute.";

/// A command from a paired person, to be carried out in order.
#[derive(Debug)]
pub(crate) struct Admitted {
    user_id: String,
    channel_id: Option<String>,
    command: ChatCommand,
}

impl DiscordLink {
    /// Decide whether `m` counts. `Some` is for [`Self::execute`].
    pub(crate) async fn receive(&self, m: Typed) -> LinkResult<Option<Admitted>> {
        if !self.is_on().await? {
            return Ok(None);
        }
        let Some(bot) = self.store.bot().await? else {
            return Ok(None);
        };
        let text = match &m.guild_id {
            None => m.content.as_str(),
            Some(guild) => {
                let channel = self.store.channel(&m.channel_id).await?;
                if channel.is_none_or(|c| c.guild_id != *guild) {
                    return Ok(None);
                }
                match without_mention(&m.content, &bot.bot_user_id) {
                    Some(rest) => rest,
                    None => return Ok(None),
                }
            }
        };
        let Some(person) = self.store.person(&m.author_id).await? else {
            let sender = self.stranger_digest(&m.author_id).await?;
            if self.base.admit_stranger(&sender).await? {
                self.base
                    .reject(&sender, "message from an account that is not on the list")
                    .await?;
            }
            return Ok(None);
        };
        if person.paired_at.is_none() {
            self.try_pairing(&m, &person, text).await?;
            return Ok(None);
        }
        let (at, channel_id) = match &m.guild_id {
            Some(_) => (
                Conversation::Channel(&m.channel_id),
                Some(m.channel_id.clone()),
            ),
            // Its own direct messages, as at pairing.
            None if person.dm_channel_id.as_deref() == Some(m.channel_id.as_str()) => {
                (Conversation::Direct(&person.user_id), None)
            }
            None => {
                self.refuse(&person, "a direct message in another conversation")
                    .await;
                return Ok(None);
            }
        };
        let age = self.now().timestamp_millis() - id_millis(m.id);
        if age < -MAX_AHEAD_MS {
            // Taking it would make every later message look old.
            self.refuse(
                &person,
                "a message dated in the future; check this PC's clock",
            )
            .await;
            return Ok(None);
        }
        if !self.store.claim(at, m.id).await? {
            self.refuse(&person, "a message that was handled before")
                .await;
            return Ok(None);
        }
        let place = Place { person, channel_id };
        let command = parse(text);
        if command == ChatCommand::Stop {
            self.stop(&place).await?;
            return Ok(None);
        }
        if age > MAX_AGE_MS {
            self.refuse(&place.person, "a message that arrived too late")
                .await;
            self.say(&place, LATE, false).await?;
            return Ok(None);
        }
        if !self.within_pace(&place.person).await {
            return Ok(None);
        }
        if place.channel_id.is_none()
            && crypto::normalise_code(text).is_some()
            && self.pairing_is_live().await?
        {
            // A code for another account, not something to tell an employee.
            self.say(&place, PAIRED_ALREADY, false).await?;
            return Ok(None);
        }
        Ok(Some(Admitted {
            user_id: place.person.user_id,
            channel_id: place.channel_id,
            command,
        }))
    }

    async fn refuse(&self, p: &Person, why: &str) {
        self.base
            .log("ownerlink.command_refused", Some(&p.sender_hash), None, why)
            .await;
    }

    /// Says so once when a person goes over.
    async fn within_pace(&self, p: &Person) -> bool {
        let now = self.now();
        let count = {
            let mut pace = self.pace.lock().unwrap_or_else(PoisonError::into_inner);
            let recent = pace.entry(p.user_id.clone()).or_default();
            while recent
                .front()
                .is_some_and(|t| now - *t >= Duration::seconds(60))
            {
                recent.pop_front();
            }
            // One more than allowed is remembered, so it is logged once.
            if recent.len() <= MAX_PER_MINUTE {
                recent.push_back(now);
                recent.len()
            } else {
                recent.len() + 1
            }
        };
        if count == MAX_PER_MINUTE + 1 {
            self.refuse(p, "too many messages; the rest of this minute is ignored")
                .await;
        }
        count <= MAX_PER_MINUTE
    }

    /// A listed account that is not paired yet: only the live code counts,
    /// and nothing is answered to anything else.
    async fn try_pairing(&self, m: &Typed, person: &Person, text: &str) -> LinkResult<()> {
        let sender = person.sender_hash.as_str();
        if !self.base.admit_stranger(sender).await? {
            return Ok(());
        }
        let direct = m.guild_id.is_none();
        let Some(code) = crypto::normalise_code(text).filter(|_| direct) else {
            return self
                .base
                .reject(sender, "message from a listed account that is not paired")
                .await;
        };
        if !self.pairing_is_live().await? {
            return self
                .base
                .reject(sender, "pairing code sent while none is live")
                .await;
        }
        if self.base.strangers().guess(sender) == Guess::OverBudget {
            return self
                .base
                .reject(
                    sender,
                    "pairing code ignored; this account has no tries left",
                )
                .await;
        }
        let Some(row) = self.base.row().await? else {
            return Ok(());
        };
        let candidate = crypto::digest(&[&row.hash_salt, "pair", &code]);
        let now = self.now();
        if self
            .store
            .pair(&candidate, &person.user_id, &m.channel_id, m.id, now)
            .await?
        {
            self.base.strangers().new_pairing();
            self.base
                .log("ownerlink.paired", Some(sender), None, "paired")
                .await;
            let Some(person) = self.store.person(&person.user_id).await? else {
                return Ok(());
            };
            let place = Place {
                person,
                channel_id: None,
            };
            return self.say(&place, PAIRED, false).await;
        }
        self.base.strangers().wrong_guess(sender);
        let burnt = self
            .base
            .store()
            .pairing_failure(
                ChannelKind::Discord,
                self.base.config().max_pairing_attempts,
            )
            .await?;
        self.base.reject(sender, "wrong pairing code").await?;
        if burnt {
            self.base.pairing_burnt(false).await?;
        }
        Ok(())
    }

    async fn stop(&self, place: &Place) -> LinkResult<()> {
        let request = StopRequest {
            channel: ChannelKind::Discord,
            sender_hash: place.person.sender_hash.clone(),
            at: self.now(),
        };
        self.base.hooks().stop.engage(&request).await;
        // Every approval code dies with the stop, as Telegram's buttons do.
        let voided = self.base.store();
        let voided = voided.void_all_tokens(ChannelKind::Discord, self.now());
        if let Err(e) = voided.await {
            // The stop holds; the app refuses approvals while it does.
            tracing::error!(error = %e, "the Discord approval codes could not be voided");
        }
        self.base
            .log(
                "ownerlink.stop",
                Some(&place.person.sender_hash),
                None,
                "emergency stop from Discord; release only at the desk",
            )
            .await;
        self.say(place, STOPPED, false).await
    }

    /// An admitted command that found too many others waiting: it is not
    /// carried out, and whoever wrote it is told so.
    pub(crate) async fn busy(&self, a: Admitted) -> LinkResult<()> {
        let person = self.store.person(&a.user_id).await?;
        let Some(person) = person.filter(|p| p.paired_at.is_some()) else {
            return Ok(());
        };
        self.base
            .log(
                "ownerlink.command_refused",
                Some(&person.sender_hash),
                None,
                format!("{:?}: too many commands were waiting", a.command.name()),
            )
            .await;
        let place = Place {
            person,
            channel_id: a.channel_id,
        };
        self.say(&place, BUSY, false).await
    }

    /// Carry out an admitted command and queue what there is to say.
    pub(crate) async fn execute(&self, a: Admitted) -> LinkResult<()> {
        // Taken off the list, switched off or paused while it waited.
        if !self.is_on().await? {
            return Ok(());
        }
        let person = self.store.person(&a.user_id).await?;
        let Some(person) = person.filter(|p| p.paired_at.is_some()) else {
            return Ok(());
        };
        if let Some(c) = &a.channel_id
            && self.store.channel(c).await?.is_none()
        {
            return Ok(());
        }
        let place = Place {
            person,
            channel_id: a.channel_id,
        };
        self.base
            .log(
                "ownerlink.command",
                Some(&place.person.sender_hash),
                None,
                format!("{:?} from Discord", a.command.name()),
            )
            .await;
        if a.command == ChatCommand::Help {
            if self.is_approver(&place.person.user_id).await? && place.channel_id.is_none() {
                return self
                    .say(&place, &format!("{HELP}{HELP_APPROVALS}"), false)
                    .await;
            }
            return self.say(&place, HELP, false).await;
        }
        if let ChatCommand::Decide { verdict, code } = &a.command {
            return self.decide(&place, *verdict, code).await;
        }
        let caller = ChatCaller {
            user_id: place.person.user_id.clone(),
            sender_hash: place.person.sender_hash.clone(),
            talking_to: place.person.talking_to.clone(),
        };
        match self.commands.run(&caller, a.command).await {
            ChatReply::Text(text) => self.say(&place, &text, false).await,
            ChatReply::Asked {
                text,
                message_id,
                employee_id,
            } => {
                self.store
                    .add_ask(&Ask {
                        message_id,
                        employee_id: employee_id.clone(),
                        user_id: caller.user_id.clone(),
                        channel_id: place.channel_id.clone(),
                        told: None,
                        created_at: self.now(),
                    })
                    .await?;
                self.store
                    .set_talking_to(&caller.user_id, &employee_id)
                    .await?;
                self.say(&place, &text, false).await
            }
        }
    }
}

/// The text after a mention of the bot at its start. `<@!id>` is the form
/// older clients write.
fn without_mention<'a>(content: &'a str, bot: &str) -> Option<&'a str> {
    let rest = content.trim_start().strip_prefix("<@")?;
    let rest = rest.strip_prefix('!').unwrap_or(rest);
    rest.strip_prefix(bot)?.strip_prefix('>')
}

#[cfg(test)]
mod tests {
    use super::without_mention;

    #[test]
    fn the_bot_is_addressed_at_the_start_only() {
        let rest = |c| without_mention(c, "123");
        assert_eq!(rest("<@123> status"), Some(" status"));
        assert_eq!(rest(" <@!123>stop"), Some("stop"));
        for other in [
            "status",
            "look: <@123> stop",
            "<@1234> stop",
            "<@&123> stop",
        ] {
            assert_eq!(rest(other), None, "{other}");
        }
    }
}
