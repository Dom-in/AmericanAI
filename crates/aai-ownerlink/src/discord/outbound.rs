//! What the bot says, and where.
//!
//! A direct message is answered in it. In a server channel others can read
//! along, so the answer goes to the person's direct messages and the channel
//! only learns that it did, unless the owner chose answers in that channel.
//!
//! Text is queued and sent under the limits. Right before sending, the
//! target is checked again: what was meant for an account or a channel that
//! has been removed is dropped.

use super::link::DiscordLink;
use super::store::{Ask, Person};
use crate::crypto;
use crate::error::{ChannelError, LinkResult};
use crate::text;
use chrono::Duration;

/// Discord takes 2000 characters; some count twice, so UTF-16 units are
/// counted and some room is left.
pub const MAX_PART: usize = 1900;
const MAX_PARTS: usize = 5;
/// All a channel learns while its answers are sent as direct messages.
pub const CHANNEL_NOTE: &str = "I answered you in a direct message.";
const REST_IN_APP: &str = "(The rest is in the app.)";
/// An unsent message or unanswered question is dropped after this.
const KEEP_HOURS: i64 = 24;

/// Who is answered, and where they wrote.
#[derive(Debug, Clone)]
pub(crate) struct Place {
    pub person: Person,
    /// `None`: in a direct message.
    pub channel_id: Option<String>,
}

impl DiscordLink {
    /// Queue `body` for `place`. `silent` messages make no sound.
    pub(super) async fn say(&self, place: &Place, body: &str, silent: bool) -> LinkResult<()> {
        let channel = match &place.channel_id {
            Some(c) => self.store.channel(c).await?,
            None => None,
        };
        let target = match &channel {
            Some(c) if c.details => Some(c.channel_id.as_str()),
            _ => place.person.dm_channel_id.as_deref(),
        };
        let Some(target) = target else {
            return Ok(());
        };
        let body = text::clean_lines(body, MAX_PART * MAX_PARTS * 2);
        for part in parts(&body) {
            self.queue(target, &part, silent).await?;
        }
        if let Some(c) = channel.filter(|c| !c.details) {
            self.queue(&c.channel_id, CHANNEL_NOTE, silent).await?;
        }
        self.outbox.notify_one();
        Ok(())
    }

    async fn queue(&self, target: &str, body: &str, silent: bool) -> LinkResult<()> {
        let nonce = crypto::random_token()?;
        self.store
            .enqueue(target, body, silent, &nonce, self.now())
            .await
    }

    async fn place_of(&self, ask: &Ask) -> LinkResult<Option<Place>> {
        let person = self.store.person(&ask.user_id).await?;
        Ok(person
            .filter(|p| p.paired_at.is_some())
            .map(|person| Place {
                person,
                channel_id: ask.channel_id.clone(),
            }))
    }

    /// The answer to a question, once. `in_private`: never in a channel,
    /// whatever was chosen for it.
    pub async fn answer(
        &self,
        ask: &Ask,
        body: &str,
        silent: bool,
        in_private: bool,
    ) -> LinkResult<()> {
        if !self.store.close_ask(&ask.message_id).await? {
            return Ok(());
        }
        let Some(mut place) = self.place_of(ask).await? else {
            return Ok(());
        };
        if in_private {
            place.channel_id = None;
        }
        self.say(&place, body, silent).await
    }

    /// Close a question without saying anything: another answer covers it.
    pub async fn close(&self, ask: &Ask) -> LinkResult<()> {
        self.store.close_ask(&ask.message_id).await.map(|_| ())
    }

    /// Say what a question waits for. The same thing is said once.
    pub async fn waiting(&self, ask: &Ask, why: &str, silent: bool) -> LinkResult<()> {
        if ask.told.as_deref() == Some(why) {
            return Ok(());
        }
        self.store.set_told(&ask.message_id, why).await?;
        match self.place_of(ask).await? {
            Some(place) => self.say(&place, why, silent).await,
            None => Ok(()),
        }
    }

    async fn may_send_to(&self, channel_id: &str) -> LinkResult<bool> {
        let direct = self
            .store
            .people()
            .await?
            .into_iter()
            .any(|p| p.paired_at.is_some() && p.dm_channel_id.as_deref() == Some(channel_id));
        Ok(direct || self.store.channel(channel_id).await?.is_some())
    }

    /// Send what is queued, as far as the limits allow. Returns how many.
    pub async fn flush(&self) -> LinkResult<usize> {
        self.store
            .drop_older(self.now() - Duration::hours(KEEP_HOURS))
            .await?;
        if !self.is_on().await? {
            return Ok(0);
        }
        let mut sent = self.flush_approvals().await?;
        while self.is_on().await? {
            let Some(item) = self.store.next_unsent().await? else {
                break;
            };
            if !self.may_send_to(&item.channel_id).await? {
                self.store.delete_outgoing(item.id).await?;
                continue;
            }
            let now = self.now();
            let wait = self.base.limiter().check_send(now).err();
            if let Some(wait) = wait {
                let secs = u64::try_from(wait.num_seconds()).unwrap_or(0).max(1);
                return Err(ChannelError::RateLimited(secs).into());
            }
            let rest = self.connected_rest()?;
            self.base.limiter().record_send(now);
            let result = rest
                .post(&item.channel_id, &item.body, &item.nonce, item.silent)
                .await;
            match result {
                Ok(_) => {
                    self.store.delete_outgoing(item.id).await?;
                    sent += 1;
                }
                Err(e) => {
                    let attempts = match &e {
                        // Waiting is not failing.
                        ChannelError::RateLimited(_) => 0,
                        // Saying it again would be refused again.
                        ChannelError::Rejected(_) => i64::MAX,
                        _ => self.store.bump_attempt(item.id).await?,
                    };
                    let refused = matches!(e, ChannelError::Rejected(_));
                    if attempts >= self.base.config().max_send_attempts {
                        self.store.delete_outgoing(item.id).await?;
                        let detail = format!("a message could not be sent: {e}");
                        self.base
                            .log("ownerlink.send_failed", None, None, detail)
                            .await;
                    }
                    if !refused {
                        return Err(self.failed(e).await);
                    }
                }
            }
        }
        Ok(sent)
    }
}

/// `body` in pieces Discord takes, cut at line ends or spaces where it can.
fn parts(body: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut rest = body.trim();
    while !rest.is_empty() {
        if out.len() == MAX_PARTS {
            if let Some(last) = out.last_mut() {
                last.push('\n');
                last.push_str(REST_IN_APP);
            }
            break;
        }
        let end = fitting(rest, MAX_PART - REST_IN_APP.len() - 1);
        let cut = if end == rest.len() {
            end
        } else {
            let head = &rest[..end];
            let near = |i: &usize| *i > end / 2;
            head.rfind('\n')
                .filter(near)
                .or_else(|| head.rfind(' ').filter(near))
                .unwrap_or(end)
        };
        out.push(rest[..cut].trim_end().to_string());
        rest = rest[cut..].trim_start();
    }
    out
}

/// The byte length of the longest start of `s` within `max` UTF-16 units.
fn fitting(s: &str, max: usize) -> usize {
    let mut units = 0;
    for (i, c) in s.char_indices() {
        units += c.len_utf16();
        if units > max {
            return i;
        }
    }
    s.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_answers_are_cut_where_they_may_be() {
        assert_eq!(parts("short"), ["short"]);
        assert!(parts("  ").is_empty());
        let text = format!("{}\n{}", "a".repeat(1500), "b".repeat(1500));
        assert_eq!(parts(&text), ["a".repeat(1500), "b".repeat(1500)]);
        let units = |p: &String| p.encode_utf16().count();
        for long in ["x".repeat(50_000), "\u{1f600}".repeat(20_000)] {
            let p = parts(&long);
            assert_eq!(p.len(), MAX_PARTS);
            assert!(p.iter().all(|p| units(p) <= MAX_PART));
            assert!(p[MAX_PARTS - 1].ends_with(REST_IN_APP));
        }
    }
}
