//! Inbound: one long-poll round and the rules for what counts.
//!
//! * Only the ONE paired sender is heard. Anything from anyone else is
//!   ignored without a reply and logged as a rejected attempt, within the
//!   per-sender rate and the global log cap (see `crate::strangers`).
//! * The only thing an unpaired sender can do is redeem a live pairing code
//!   from a private chat. Each sender has a small budget of wrong codes;
//!   the code burns only after `max_pairing_attempts` counted wrong codes.
//! * Decisions come only from button presses carrying a single-use token
//!   bound to one approval and to the message it was sent on. Free text
//!   never approves anything.
//! * "/stop" engages the emergency stop; releasing it is desk-only.

use super::OwnerLink;
use crate::channel::{
    InboundEvent, InboundKind, MessageRef, OutboundMessage, OwnerChannel, PeerAddress,
};
use crate::crypto;
use crate::error::{ChannelError, LinkError, LinkResult};
use crate::hooks::DecisionOutcome;
use crate::model::{ChannelDecision, PhoneVerdict, StopRequest};
use crate::store::{ChannelRow, TokenUse};
use crate::strangers::Guess;
use crate::text;

/// Prefix of our button data. Telegram allows 1-64 bytes of callback_data.
pub(crate) const TOKEN_PREFIX: &str = "t:";
/// The reply to a button press while the desktop app is locked.
pub const LOCKED_REPLY: &str = "The app is locked; unlock it at the desk.";

pub(crate) const UNAUTHORIZED_TEXT: &str =
    "The bot token was refused. Set the integration up again at the desk.";
pub(crate) const CONFLICT_TEXT: &str = "Another program is reading this bot's updates (a webhook or a second AmericanAI). Fix that, then resume.";

fn is_stop(text: &str) -> bool {
    let t = text.trim();
    let cmd = t.split('@').next().unwrap_or(t);
    cmd.eq_ignore_ascii_case("/stop") && (t == cmd || !t[cmd.len() + 1..].contains(' '))
}

impl OwnerLink {
    /// One `getUpdates` round. Returns the number of events handled.
    pub async fn poll_once(&self) -> LinkResult<usize> {
        let now = self.clock.now();
        if let Err(wait) = self.limiter().check_blocked(now) {
            return Err(ChannelError::RateLimited(wait.num_seconds().max(1) as u64).into());
        }
        if !self.should_run().await? {
            return Ok(0);
        }
        let channel = self.channel().await?;
        let offset = self.enabled_row().await?.poll_offset;
        let batch = match channel.poll(offset, self.config().poll_timeout_secs).await {
            Ok(b) => b,
            Err(e) => return Err(self.channel_failed(e).await),
        };
        let mut handled = 0;
        // After a failure the rest is read again later, except that a "/stop"
        // further on does not wait for the message before it.
        let mut failed = None;
        for event in batch.events {
            let next = event.cursor + 1;
            if failed.is_some() && !matches!(&event.kind, InboundKind::Text(t) if is_stop(t)) {
                continue;
            }
            if let Err(e) = self.handle(channel.as_ref(), event).await {
                failed.get_or_insert(e);
            } else if failed.is_none() {
                match self.store.set_offset(self.kind, next).await {
                    Ok(()) => {
                        self.stopped_by().remove(&(next - 1));
                        handled += 1;
                    }
                    Err(e) => failed = Some(e),
                }
            }
        }
        if let Some(e) = failed {
            return Err(e);
        }
        if let Some(next) = batch.next_cursor {
            self.store.set_offset(self.kind, next).await?;
        }
        Ok(handled)
    }

    /// Classify a channel failure: honour 429, stop on credential problems.
    pub(crate) async fn channel_failed(&self, e: ChannelError) -> LinkError {
        match &e {
            ChannelError::RateLimited(secs) => self.limiter().block_for(self.clock.now(), *secs),
            ChannelError::Unauthorized => self.fail(UNAUTHORIZED_TEXT).await,
            ChannelError::Conflict(_) => self.fail(CONFLICT_TEXT).await,
            _ => {}
        }
        e.into()
    }

    async fn handle(&self, channel: &dyn OwnerChannel, ev: InboundEvent) -> LinkResult<()> {
        let row = self.enabled_row().await?;
        let sender = self.sender_hash(&row.hash_salt, &ev.sender.chat_id, &ev.sender.user_id);
        let is_owner = row.is_paired()
            && row.sender_chat_id.as_deref() == Some(ev.sender.chat_id.as_str())
            && row.sender_user_id.as_deref() == Some(ev.sender.user_id.as_str());
        if !is_owner && !self.admit_stranger(&sender).await? {
            return Ok(());
        }
        match ev.kind {
            // First of all: nothing the stop does not need may fail before it.
            InboundKind::Text(t) if is_owner && is_stop(&t) => {
                self.stop(channel, &ev.sender.chat_id, &sender, ev.cursor)
                    .await
            }
            InboundKind::Text(t) => {
                if self
                    .try_pairing(&row, &ev.sender, &sender, is_owner, &t)
                    .await?
                {
                    return Ok(());
                }
                if !is_owner {
                    return self
                        .reject(&sender, "message from an unpaired sender")
                        .await;
                }
                self.log(
                    "ownerlink.ignored_text",
                    Some(&sender),
                    None,
                    "free text from the paired sender; nothing done",
                )
                .await;
                self.store
                    .enqueue(
                        self.kind,
                        "help",
                        text::HELP_TEXT,
                        None,
                        None,
                        false,
                        self.clock.now(),
                    )
                    .await?;
                self.wake();
                Ok(())
            }
            InboundKind::Button {
                event_id,
                data,
                message,
            } => {
                if !is_owner {
                    return self
                        .reject(&sender, "button press from an unpaired sender")
                        .await;
                }
                self.decide(channel, &sender, &event_id, &data, message.as_ref())
                    .await
            }
            InboundKind::Other => {
                if !is_owner {
                    return self.reject(&sender, "update from an unpaired sender").await;
                }
                Ok(())
            }
        }
    }

    /// Returns true when the text was handled as a pairing attempt.
    async fn try_pairing(
        &self,
        row: &ChannelRow,
        who: &crate::channel::SenderIdentity,
        sender: &str,
        is_owner: bool,
        t: &str,
    ) -> LinkResult<bool> {
        let now = self.clock.now();
        let Some(pairing) = self.store.pairing(self.kind).await? else {
            return Ok(false);
        };
        if pairing.expires_at <= now {
            self.store.clear_pairing(self.kind).await?;
            return Ok(false);
        }
        let Some(code) = crypto::normalise_code(t) else {
            return Ok(false);
        };
        if !who.private_chat {
            self.reject(sender, "pairing code sent from a group chat")
                .await?;
            return Ok(true);
        }
        if !is_owner && self.strangers().guess(sender) == Guess::OverBudget {
            // Not checked and not counted: one sender cannot burn the code.
            self.reject(
                sender,
                "pairing code ignored; this sender has no tries left",
            )
            .await?;
            return Ok(true);
        }
        let candidate = crypto::digest(&[&row.hash_salt, "pair", &code]);
        let replaced = row.is_paired() && !is_owner;
        if self
            .store
            .complete_pairing(
                self.kind,
                &candidate,
                &who.chat_id,
                &who.user_id,
                sender,
                now,
            )
            .await?
        {
            self.strangers().new_pairing();
            let detail = if replaced {
                "paired; replaced the previous sender"
            } else {
                "paired"
            };
            self.log("ownerlink.paired", Some(sender), None, detail)
                .await;
            self.store
                .enqueue(
                    self.kind,
                    "paired",
                    text::PAIRED_TEXT,
                    None,
                    None,
                    false,
                    now,
                )
                .await?;
            self.wake();
            return Ok(true);
        }
        if is_owner {
            // A wrong code from the current sender is just ignored text.
            return Ok(false);
        }
        self.strangers().wrong_guess(sender);
        let burnt = self
            .store
            .pairing_failure(self.kind, self.config().max_pairing_attempts)
            .await?;
        self.reject(sender, "wrong pairing code").await?;
        if burnt {
            self.pairing_burnt(row.is_paired()).await?;
        }
        Ok(true)
    }

    /// Stop first, answer second, keep records last. If the records cannot be
    /// written the message is read again later, only to complete them.
    async fn stop(
        &self,
        channel: &dyn OwnerChannel,
        chat_id: &str,
        sender: &str,
        cursor: i64,
    ) -> LinkResult<()> {
        let now = self.clock.now();
        if !self.stopped_by().contains(&cursor) {
            let request = StopRequest {
                channel: self.kind,
                sender_hash: sender.to_string(),
                at: now,
            };
            let body = if self.hooks.stop.engage(&request).await.saved {
                text::STOPPED_TEXT
            } else {
                text::STOPPED_NOT_SAVED_TEXT
            };
            let queued = self
                .store
                .enqueue(self.kind, "stop", body, None, None, false, now)
                .await;
            if let Err(e) = queued {
                // The queue is in the database: answer without it.
                tracing::error!(error = %e, "the answer to /stop could not be queued");
                let answer = OutboundMessage {
                    text: body.to_string(),
                    buttons: Vec::new(),
                };
                let to = PeerAddress {
                    chat_id: chat_id.to_string(),
                };
                self.limiter().record_send(now);
                if let Err(e) = channel.send(&to, &answer).await {
                    return Err(self.channel_failed(e).await);
                }
            }
            self.stopped_by().insert(cursor);
        }
        self.store.void_all_tokens(self.kind, now).await?;
        self.log(
            "ownerlink.stop",
            Some(sender),
            None,
            "emergency stop from the paired phone; release only at the desk",
        )
        .await;
        // Last: the runner drops this poll to send the answer.
        self.wake();
        Ok(())
    }

    async fn decide(
        &self,
        channel: &dyn OwnerChannel,
        sender: &str,
        event_id: &str,
        data: &str,
        message: Option<&MessageRef>,
    ) -> LinkResult<()> {
        let now = self.clock.now();
        let used = match data.strip_prefix(TOKEN_PREFIX) {
            Some(token) if !token.is_empty() && token.len() <= 62 => {
                let hash = crypto::digest(&["token", token]);
                self.store
                    .consume_token(self.kind, &hash, message.map(|m| m.0.as_str()), now)
                    .await?
            }
            _ => TokenUse::Unknown,
        };
        let TokenUse::Valid {
            approval_id,
            approval_kind,
            verdict,
        } = used
        else {
            let why = match used {
                TokenUse::AlreadyUsed => "token already used",
                TokenUse::Expired => "token expired",
                TokenUse::WrongMessage => "token not from this message",
                _ => "unknown token",
            };
            self.log("ownerlink.decision_refused", Some(sender), None, why)
                .await;
            self.answer(
                channel,
                event_id,
                "This button is no longer valid. Decide at your desk.",
            )
            .await;
            return Ok(());
        };
        let decision = ChannelDecision {
            channel: self.kind,
            approval_id: approval_id.clone(),
            approval_kind,
            verdict,
            sender_hash: sender.to_string(),
            decided_at: now,
        };
        let outcome = self.hooks.decisions.decide(&decision).await;
        let (kind, detail, reply) = decision_words(&outcome, verdict, "the phone");
        self.log(kind, Some(sender), Some(&approval_id), detail)
            .await;
        self.answer(channel, event_id, reply).await;
        Ok(())
    }

    /// Acknowledge a press. Failures are logged, never fatal; a 429 is honoured.
    async fn answer(&self, channel: &dyn OwnerChannel, event_id: &str, reply: &str) {
        if self.limiter().check_blocked(self.clock.now()).is_err() {
            return;
        }
        if let Err(e) = channel.answer_button(event_id, reply).await {
            tracing::warn!(error = %e, "owner link could not acknowledge a button");
            let _ = self.channel_failed(e).await;
        }
    }
}

/// The event kind, its detail and the reply for what the app did with a
/// decision taken `from` an owner channel.
pub(crate) fn decision_words(
    outcome: &DecisionOutcome,
    verdict: PhoneVerdict,
    from: &str,
) -> (&'static str, String, &'static str) {
    let (detail, reply) = match (outcome, verdict) {
        (DecisionOutcome::Applied, PhoneVerdict::AllowOnce) => {
            (format!("allowed once from {from}"), "Allowed once.")
        }
        (DecisionOutcome::Applied, PhoneVerdict::Deny) => {
            (format!("denied from {from}"), "Denied.")
        }
        (DecisionOutcome::AlreadyDecided, _) => {
            ("already decided elsewhere".to_string(), "Already decided.")
        }
        (DecisionOutcome::Refused(r), _) => (
            format!("refused by the app: {}", text::clean(r, 200)),
            "Not applied. Check your desk.",
        ),
        (DecisionOutcome::Locked, _) => ("refused: the app is locked".to_string(), LOCKED_REPLY),
    };
    let kind = match outcome {
        DecisionOutcome::Locked => "ownerlink.decision_refused",
        _ => "ownerlink.decision",
    };
    (kind, detail, reply)
}

#[cfg(test)]
mod tests {
    use super::is_stop;

    #[test]
    fn stop_command_forms() {
        assert!(is_stop("/stop"));
        assert!(is_stop(" /STOP "));
        assert!(is_stop("/stop@my_bot"));
        assert!(!is_stop("/stopper"));
        assert!(!is_stop("please /stop"));
    }
}
