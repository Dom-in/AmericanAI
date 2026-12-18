//! Outbound: send queued notices to the paired sender under the rate limit.
//!
//! Approval messages get fresh single-use tokens at send time, one per
//! button. Only the digest is stored; the raw token exists only in the
//! button. "Allow once" is offered only when the action may be approved off
//! the desk; "Deny" always is.

use super::OwnerLink;
use super::inbound::TOKEN_PREFIX;
use crate::channel::{Button, OutboundMessage, PeerAddress};
use crate::crypto;
use crate::error::{ChannelError, LinkResult};
use crate::model::PhoneVerdict;
use crate::store::OutboxRow;
use chrono::{DateTime, Duration, Utc};

/// Messages handled per flush; the runner calls again.
const BATCH: i64 = 10;

impl OwnerLink {
    /// Send what is queued, as far as the rate limit allows. Returns how
    /// many messages were sent. Deferred messages stay queued.
    pub async fn flush_outbox(&self) -> LinkResult<usize> {
        let Some(row) = self.row().await? else {
            return Ok(0);
        };
        if !row.enabled || row.paused || row.last_error.is_some() {
            return Ok(0);
        }
        let Some(chat_id) = row.sender_chat_id.clone().filter(|_| row.is_paired()) else {
            return Ok(0);
        };
        let to = PeerAddress { chat_id };
        let mut sent = 0;
        for item in self.store.pending(self.kind, BATCH).await? {
            let now = self.clock.now();
            if self.limiter().check_send(now).is_err() {
                break;
            }
            let ttl = Duration::seconds(self.config().token_ttl_secs);
            if item.approval_id.is_some() && item.created_at + ttl <= now {
                self.store.drop_item(item.id).await?;
                self.log(
                    "ownerlink.expired_before_send",
                    None,
                    item.approval_id.as_deref(),
                    "approval message expired before it could be sent",
                )
                .await;
                continue;
            }
            let channel = self.channel().await?;
            let (msg, hashes) = self.build(&item, now).await?;
            self.limiter().record_send(now);
            match channel.send(&to, &msg).await {
                Ok(message_ref) => {
                    for h in &hashes {
                        self.store.bind_token(h, &message_ref.0).await?;
                    }
                    self.store.mark_sent(item.id, now).await?;
                    sent += 1;
                }
                Err(e) => {
                    for h in &hashes {
                        self.store.delete_token(h).await?;
                    }
                    if !matches!(e, ChannelError::RateLimited(_)) {
                        let attempts = self.store.bump_attempt(item.id).await?;
                        if attempts >= self.config().max_send_attempts {
                            self.store.drop_item(item.id).await?;
                            self.log(
                                "ownerlink.send_failed",
                                None,
                                item.approval_id.as_deref(),
                                format!("gave up after {attempts} attempts: {e}"),
                            )
                            .await;
                        }
                    }
                    return Err(self.channel_failed(e).await);
                }
            }
        }
        Ok(sent)
    }

    /// The message for one queued item, and the digests of its new tokens.
    async fn build(
        &self,
        item: &OutboxRow,
        now: DateTime<Utc>,
    ) -> LinkResult<(OutboundMessage, Vec<String>)> {
        let mut msg = OutboundMessage {
            text: item.body.clone(),
            buttons: Vec::new(),
        };
        let mut hashes = Vec::new();
        let (Some(approval_id), Some(approval_kind)) = (&item.approval_id, &item.approval_kind)
        else {
            return Ok((msg, hashes));
        };
        let expires = now + Duration::seconds(self.config().token_ttl_secs);
        let mut verdicts = Vec::with_capacity(2);
        if item.phone_approvable {
            verdicts.push((PhoneVerdict::AllowOnce, "Allow once"));
        }
        verdicts.push((PhoneVerdict::Deny, "Deny"));
        for (verdict, label) in verdicts {
            let token = crypto::random_token()?;
            let hash = crypto::digest(&["token", &token]);
            self.store
                .insert_token(
                    self.kind,
                    &hash,
                    approval_id,
                    approval_kind,
                    verdict,
                    expires,
                    now,
                )
                .await?;
            hashes.push(hash);
            msg.buttons.push(Button {
                label: label.to_string(),
                data: format!("{TOKEN_PREFIX}{token}"),
            });
        }
        Ok((msg, hashes))
    }
}
