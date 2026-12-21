//! Deciding held actions from Discord. Off by default; the owner turns it on
//! at the desk for ONE confirmed account, which then counts as the link's one
//! paired sender, exactly as a paired Telegram phone does. The rules are
//! Telegram's ([`crate::link`]), with a typed one-time code in place of a
//! button:
//!
//! * only that account, only in its own direct messages with the bot, by
//!   user id; never in a server channel and never another account on the list;
//! * a message about a held action carries a fresh 8-character code, kept
//!   only as digests, one per verdict, bound to that direct message. It works
//!   once and runs out like a button: deciding with it voids the other;
//! * what may not be approved off the desk ([`phone_may_approve`]) gets only
//!   the code to deny it, and the bot says why "approve" does nothing;
//! * each message acts once, also after a restart ([`super::inbound`]), and
//!   an edited message is never read;
//! * the emergency stop voids every code, and the app refuses approvals while
//!   it is engaged;
//! * every decision and refusal is an owner-link event, audited by the app.
//!
//! [`phone_may_approve`]: crate::phone_may_approve

use super::link::DiscordLink;
use super::outbound::Place;
use super::store::Person;
use crate::crypto;
use crate::error::{ChannelError, LinkError, LinkResult};
use crate::link::{OwnerLink, decision_words, require_owner};
use crate::model::{ChannelDecision, ChannelKind, PhoneVerdict};
use crate::store::{OutboxRow, TokenUse};
use crate::text;
use aai_security::Actor;
use chrono::{DateTime, Duration, Utc};

const KIND: ChannelKind = ChannelKind::Discord;
/// Queued messages handled per round.
const BATCH: i64 = 10;

const OFF: &str = "Approvals from Discord are off for this account. Decide in the app on your PC.";
const ONLY_DIRECT: &str = "Approvals count only in your direct messages with me, never in a server channel. Nothing was decided.";
const DESK_ONLY: &str =
    "This one can only be approved in the app on your PC. You can deny it here.";
const NOT_VALID: &str = "That code is not valid any more. Decide in the app on your PC.";

/// The digest kept for a typed code. The verdict is part of it, so "approve"
/// with the code of a deny-only message matches nothing.
fn code_hash(verdict: PhoneVerdict, code: &str) -> String {
    crypto::digest(&["discord-code", verdict.as_str(), code])
}

/// `K7QX2MPA` as `K7QX-2MPA`, easier to read and type.
fn shown(code: &str) -> String {
    let (a, b) = code.split_at(code.len() / 2);
    format!("{a}-{b}")
}

impl DiscordLink {
    /// The owner link under the bot. The app's approval feed queues held
    /// actions here; nothing is queued while approvals from Discord are off.
    pub fn approvals(&self) -> &OwnerLink {
        &self.base
    }

    /// Desk: nobody decides approvals from Discord, and every code dies.
    /// Open to everyone: taking exposure away must always be possible.
    pub async fn approvals_off(&self) -> LinkResult<()> {
        let was = self.approver().await?;
        self.store.clear_approver(self.now()).await?;
        if let Some(p) = was {
            self.base
                .log(
                    "ownerlink.approvals_off",
                    Some(&p.sender_hash),
                    None,
                    "approvals from Discord turned off at the desk",
                )
                .await;
        }
        self.bump();
        Ok(())
    }

    /// Desk: let `user_id`, a confirmed account on the list, decide approvals
    /// in its direct messages, instead of any account chosen before. Needs
    /// the owner, signed in at the desk.
    pub async fn set_approver(&self, actor: &Actor, user_id: &str) -> LinkResult<()> {
        let now = self.now();
        require_owner(actor)?;
        if !self.is_on().await? {
            return Err(LinkError::NotSetUp);
        }
        let person = self.store.person(user_id).await?;
        let Some((person, dm)) = person
            .filter(|p| p.paired_at.is_some())
            .and_then(|p| p.dm_channel_id.clone().map(|dm| (p, dm)))
        else {
            return Err(LinkError::Invalid(
                "only a confirmed account on the list can decide approvals".into(),
            ));
        };
        if !self.store.set_approver(&person, &dm, now).await? {
            return Err(LinkError::NotSetUp);
        }
        self.base
            .log(
                "ownerlink.approvals_on",
                Some(&person.sender_hash),
                None,
                "approvals from Discord turned on at the desk for one confirmed account, in its direct messages only",
            )
            .await;
        self.bump();
        Ok(())
    }

    /// The account chosen for approvals, while it is still on the list,
    /// confirmed, and in the direct messages it was chosen in.
    pub(super) async fn approver(&self) -> LinkResult<Option<Person>> {
        let Some(row) = self.base.row().await?.filter(|r| r.enabled) else {
            return Ok(None);
        };
        let (Some(dm), Some(user)) = (row.sender_chat_id, row.sender_user_id) else {
            return Ok(None);
        };
        let person = self.store.person(&user).await?;
        Ok(person.filter(|p| p.paired_at.is_some() && p.dm_channel_id.as_deref() == Some(&dm)))
    }

    /// Whether an account may decide approvals from Discord now.
    pub async fn approvals_on(&self) -> LinkResult<bool> {
        Ok(self.approver().await?.is_some())
    }

    /// Whether `user_id` may decide approvals now.
    pub(super) async fn is_approver(&self, user_id: &str) -> LinkResult<bool> {
        Ok(self.approver().await?.is_some_and(|p| p.user_id == user_id))
    }

    /// Taken off the list: if it was the one deciding, nobody is.
    pub(super) async fn forget_approver(&self, user_id: &str) -> LinkResult<()> {
        let row = self.base.row().await?;
        if row.is_some_and(|r| r.sender_user_id.as_deref() == Some(user_id)) {
            self.store.clear_approver(self.now()).await?;
        }
        Ok(())
    }

    /// "approve CODE" or "deny CODE" from a paired account.
    pub(super) async fn decide(
        &self,
        place: &Place,
        verdict: PhoneVerdict,
        code: &str,
    ) -> LinkResult<()> {
        let sender = place.person.sender_hash.as_str();
        let direct = Place {
            person: place.person.clone(),
            channel_id: None,
        };
        if place.channel_id.is_some() {
            self.refuse_decision(sender, "a decision written in a server channel")
                .await;
            return self.say(&direct, ONLY_DIRECT, false).await;
        }
        let Some(dm) = place.person.dm_channel_id.as_deref() else {
            return Ok(());
        };
        if !self.is_approver(&place.person.user_id).await? {
            let why = "a decision from an account that may not decide approvals";
            self.refuse_decision(sender, why).await;
            return self.say(&direct, OFF, false).await;
        }
        let now = self.now();
        let store = self.base.store();
        let used = store
            .consume_token(KIND, &code_hash(verdict, code), Some(dm), now)
            .await?;
        let TokenUse::Valid {
            approval_id,
            approval_kind,
            verdict,
        } = used
        else {
            let desk_only = verdict == PhoneVerdict::AllowOnce
                && used == TokenUse::Unknown
                && store
                    .live_token(KIND, &code_hash(PhoneVerdict::Deny, code), now)
                    .await?;
            let (why, reply) = match used {
                _ if desk_only => ("only the desk can approve this action", DESK_ONLY),
                TokenUse::AlreadyUsed => ("code already used", NOT_VALID),
                TokenUse::Expired => ("code expired", NOT_VALID),
                TokenUse::WrongMessage => ("code not from this conversation", NOT_VALID),
                _ => ("unknown code", NOT_VALID),
            };
            self.refuse_decision(sender, why).await;
            return self.say(&direct, reply, false).await;
        };
        let decision = ChannelDecision {
            channel: KIND,
            approval_id: approval_id.clone(),
            approval_kind,
            verdict,
            sender_hash: sender.to_string(),
            decided_at: now,
        };
        let outcome = self.base.hooks().decisions.decide(&decision).await;
        let (kind, detail, reply) = decision_words(&outcome, verdict, "Discord");
        self.base
            .log(kind, Some(sender), Some(&approval_id), detail)
            .await;
        self.say(&direct, reply, false).await
    }

    async fn refuse_decision(&self, sender: &str, why: &str) {
        self.base
            .log("ownerlink.decision_refused", Some(sender), None, why)
            .await;
    }

    /// Send queued messages about held actions to the chosen account, each
    /// with a fresh code. Returns how many were sent.
    pub(super) async fn flush_approvals(&self) -> LinkResult<usize> {
        let store = self.base.store();
        let Some(dm) = self.approver().await?.and_then(|p| p.dm_channel_id) else {
            // Chosen, then unconfirmed or gone: nobody decides from Discord.
            if self.base.row().await?.is_some_and(|r| r.is_paired()) {
                self.store.clear_approver(self.now()).await?;
                self.base
                    .log(
                        "ownerlink.approvals_off",
                        None,
                        None,
                        "the account chosen for approvals is no longer confirmed; approvals from Discord are off",
                    )
                    .await;
            }
            return Ok(0);
        };
        let ttl = Duration::seconds(self.base.config().token_ttl_secs);
        let mut sent = 0;
        for item in store.pending(KIND, BATCH).await? {
            let now = self.now();
            if let Err(wait) = self.base.limiter().check_send(now) {
                let secs = u64::try_from(wait.num_seconds()).unwrap_or(0).max(1);
                return Err(ChannelError::RateLimited(secs).into());
            }
            if item.approval_id.is_some() && item.created_at + ttl <= now {
                store.drop_item(item.id).await?;
                self.base
                    .log(
                        "ownerlink.expired_before_send",
                        None,
                        item.approval_id.as_deref(),
                        "approval message expired before it could be sent",
                    )
                    .await;
                continue;
            }
            let rest = self.connected_rest()?;
            let (body, hashes) = self.approval_message(&item, ttl, now).await?;
            let nonce = crypto::random_token()?;
            self.base.limiter().record_send(now);
            let result = rest.post(&dm, &body, &nonce, false).await;
            if result.is_ok() {
                for h in &hashes {
                    store.bind_token(h, &dm).await?;
                }
                store.mark_sent(item.id, now).await?;
                sent += 1;
                continue;
            }
            for h in &hashes {
                store.delete_token(h).await?;
            }
            let Err(e) = result else { continue };
            let attempts = match &e {
                ChannelError::RateLimited(_) => 0,
                ChannelError::Rejected(_) => i64::MAX,
                _ => store.bump_attempt(item.id).await?,
            };
            if attempts >= self.base.config().max_send_attempts {
                store.drop_item(item.id).await?;
                self.base
                    .log(
                        "ownerlink.send_failed",
                        None,
                        item.approval_id.as_deref(),
                        format!("an approval message could not be sent: {e}"),
                    )
                    .await;
            }
            if !matches!(e, ChannelError::Rejected(_)) {
                return Err(self.failed(e).await);
            }
        }
        Ok(sent)
    }

    /// The text of one queued item and the digests of its new codes.
    async fn approval_message(
        &self,
        item: &OutboxRow,
        ttl: Duration,
        now: DateTime<Utc>,
    ) -> LinkResult<(String, Vec<String>)> {
        let mut body = text::clean_lines(&item.body, text::MAX_MESSAGE_CHARS + 1);
        let (Some(approval_id), Some(approval_kind)) = (&item.approval_id, &item.approval_kind)
        else {
            return Ok((body, Vec::new()));
        };
        let code = crypto::pairing_code()?;
        let mut verdicts = Vec::with_capacity(2);
        if item.phone_approvable {
            verdicts.push(PhoneVerdict::AllowOnce);
        }
        verdicts.push(PhoneVerdict::Deny);
        let mut hashes = Vec::with_capacity(2);
        for verdict in verdicts {
            let hash = code_hash(verdict, &code);
            self.base
                .store()
                .insert_token(
                    KIND,
                    &hash,
                    approval_id,
                    approval_kind,
                    verdict,
                    now + ttl,
                    now,
                )
                .await?;
            hashes.push(hash);
        }
        let code = shown(&code);
        body.push_str("\n\n");
        if item.phone_approvable {
            body.push_str(&format!(
                "To allow only this action, once, write: **approve {code}**\n"
            ));
        }
        body.push_str(&format!(
            "To refuse it, write: **deny {code}**\nThe code works once, only here, for {} minutes.",
            ttl.num_minutes()
        ));
        Ok((body, hashes))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_are_shown_in_two_halves_and_bound_to_a_verdict() {
        assert_eq!(shown("K7QX2MPA"), "K7QX-2MPA");
        assert_ne!(
            code_hash(PhoneVerdict::AllowOnce, "K7QX2MPA"),
            code_hash(PhoneVerdict::Deny, "K7QX2MPA")
        );
    }
}
