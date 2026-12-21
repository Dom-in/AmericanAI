//! [`OwnerLink`]: the security engine shared by every owner channel, and the
//! desk commands (enable, pair, unpair, pause, resume, disable, status, test).
//!
//! Off by default. Until the owner enables a channel at the desk nothing is
//! stored and no request is made. Before pairing completes the only network
//! traffic is the owner-started credential check and, while a pairing code is
//! live, polling for that code.

mod config;
mod guard;
mod inbound;
mod outbound;
mod remind;
mod resend;

pub use config::{LinkConfig, integration_info};
pub use inbound::LOCKED_REPLY;
pub(crate) use inbound::decision_words;
pub use remind::Reminder;
pub use resend::Resend;

use crate::channel::{ChannelFactory, OwnerChannel};
use crate::crypto;
use crate::error::{LinkError, LinkResult};
use crate::hooks::Hooks;
use crate::model::{
    ChannelKind, IntegrationStatus, LinkEvent, Notice, PairingCode, StatusView, phone_may_approve,
};
use crate::ratelimit::Limiter;
use crate::store::{ChannelRow, Store, StoredEvent};
use crate::strangers::StrangerGuard;
use crate::text;
use aai_gateway::SecretStore;
use aai_security::{Actor, AuthStrength, Clock, Role};
use chrono::Duration;
use std::collections::HashSet;
use std::sync::{Arc, Mutex, PoisonError};
use tokio::sync::Notify;

/// Owner-only actions need a person with a verified session. A model that
/// sees a pairing code could otherwise pair its own phone and approve work.
/// The owner, signed in at the desk. Whoever sets up or pairs the link
/// decides held actions as the owner from then on, so no other role may,
/// and no session made from a phone may either.
pub(crate) fn require_owner(actor: &Actor) -> LinkResult<()> {
    match actor.human() {
        Some(h)
            if h.role() == Role::Owner
                && matches!(h.auth(), AuthStrength::Unlocked | AuthStrength::Password) =>
        {
            Ok(())
        }
        _ => Err(LinkError::NotAuthorised),
    }
}

pub struct OwnerLink {
    kind: ChannelKind,
    store: Store,
    secrets: Arc<dyn SecretStore>,
    factory: Arc<dyn ChannelFactory>,
    hooks: Hooks,
    clock: Arc<dyn Clock>,
    cfg: LinkConfig,
    limiter: Mutex<Limiter>,
    strangers: Mutex<StrangerGuard>,
    connected: Mutex<Option<Arc<dyn OwnerChannel>>>,
    wake: Notify,
    /// Each "/stop" carried out whose message is not confirmed yet: read
    /// again, it neither stops nor answers a second time.
    stopped_by: Mutex<HashSet<i64>>,
}

impl OwnerLink {
    pub fn new(
        pool: sqlx::SqlitePool,
        secrets: Arc<dyn SecretStore>,
        factory: Arc<dyn ChannelFactory>,
        hooks: Hooks,
        clock: Arc<dyn Clock>,
        cfg: LinkConfig,
    ) -> Self {
        Self {
            kind: factory.kind(),
            store: Store::new(pool),
            secrets,
            factory,
            hooks,
            clock,
            limiter: Mutex::new(Limiter::new(cfg.max_messages_per_minute)),
            strangers: Mutex::new(StrangerGuard::new(
                cfg.max_stranger_messages_per_minute,
                cfg.max_rejected_events_per_minute,
                cfg.max_pairing_attempts_per_sender,
            )),
            cfg,
            connected: Mutex::new(None),
            wake: Notify::new(),
            stopped_by: Mutex::default(),
        }
    }

    pub fn kind(&self) -> ChannelKind {
        self.kind
    }

    pub(crate) fn store(&self) -> &Store {
        &self.store
    }

    pub(crate) fn hooks(&self) -> &Hooks {
        &self.hooks
    }

    pub(crate) fn clock(&self) -> &Arc<dyn Clock> {
        &self.clock
    }

    pub(crate) fn config(&self) -> &LinkConfig {
        &self.cfg
    }

    pub(crate) fn limiter(&self) -> std::sync::MutexGuard<'_, Limiter> {
        self.limiter.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn strangers(&self) -> std::sync::MutexGuard<'_, StrangerGuard> {
        self.strangers
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn stopped_by(&self) -> std::sync::MutexGuard<'_, HashSet<i64>> {
        self.stopped_by
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn wake(&self) {
        self.wake.notify_one();
    }

    pub(crate) async fn woken(&self) {
        self.wake.notified().await;
    }

    pub(crate) fn sender_hash(&self, salt: &str, chat_id: &str, user_id: &str) -> String {
        crypto::digest(&[salt, self.kind.as_str(), chat_id, user_id])
    }

    pub(crate) async fn row(&self) -> LinkResult<Option<ChannelRow>> {
        self.store.channel(self.kind).await
    }

    async fn enabled_row(&self) -> LinkResult<ChannelRow> {
        self.row()
            .await?
            .filter(|r| r.enabled)
            .ok_or(LinkError::NotSetUp)
    }

    /// Record an event locally and in the app's audit trail. Never fails the caller.
    pub(crate) async fn log(
        &self,
        kind: &'static str,
        sender_hash: Option<&str>,
        approval_id: Option<&str>,
        detail: impl Into<String>,
    ) {
        let event = LinkEvent {
            channel: self.kind,
            kind,
            sender_hash: sender_hash.map(str::to_string),
            approval_id: approval_id.map(str::to_string),
            detail: detail.into(),
            at: self.clock.now(),
        };
        if let Err(e) = self.store.record_event(&event).await {
            tracing::error!(error = %e, kind, "owner link event not stored");
        }
        self.hooks.audit.record(&event).await;
    }

    /// The connected channel, built from the credential in the key store.
    pub(crate) async fn channel(&self) -> LinkResult<Arc<dyn OwnerChannel>> {
        if let Some(c) = self
            .connected
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
        {
            return Ok(c);
        }
        let row = self.enabled_row().await?;
        let reference = row.secret_ref.ok_or(LinkError::NotSetUp)?;
        let secret = self
            .secrets
            .get(&reference)
            .map_err(|_| LinkError::Secret)?
            .ok_or(LinkError::NotSetUp)?;
        let c = self.factory.connect(&secret)?;
        *self
            .connected
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(c.clone());
        Ok(c)
    }

    fn forget_channel(&self) {
        *self
            .connected
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = None;
    }

    /// Desk: enable the integration with a credential (Telegram: the bot
    /// token from BotFather). Checks it with the service, stores it only in
    /// the key store, and resets any earlier pairing.
    pub async fn enable(&self, actor: &Actor, secret: &str) -> LinkResult<StatusView> {
        require_owner(actor)?;
        let secret = secret.trim();
        if secret.is_empty()
            || secret.len() > 256
            || secret.chars().any(|c| c.is_whitespace() || c.is_control())
        {
            return Err(LinkError::Invalid(
                "that does not look like a bot token".into(),
            ));
        }
        let channel = self.factory.connect(secret)?;
        channel.verify().await.map_err(|e| match e {
            crate::ChannelError::Unauthorized => {
                LinkError::Invalid("the bot token was refused".into())
            }
            other => LinkError::Channel(other),
        })?;
        let reference = self.kind.secret_ref();
        self.secrets
            .set(reference, secret)
            .map_err(|_| LinkError::Secret)?;
        let salt = crypto::random_salt()?;
        self.store
            .enable(self.kind, reference, &salt, self.clock.now())
            .await?;
        self.strangers().new_pairing();
        self.stopped_by().clear();
        *self
            .connected
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(channel);
        self.log(
            "ownerlink.enabled",
            None,
            None,
            "integration enabled; pairing needed",
        )
        .await;
        self.wake();
        self.status().await
    }

    /// Desk: show a one-time code. Also used to re-pair: the old sender stays
    /// until the new code is redeemed, then is replaced.
    pub async fn begin_pairing(&self, actor: &Actor) -> LinkResult<PairingCode> {
        require_owner(actor)?;
        let row = self.enabled_row().await?;
        let code = crypto::pairing_code()?;
        let now = self.clock.now();
        let expires_at = now + Duration::seconds(self.cfg.pairing_ttl_secs);
        let hash = crypto::digest(&[&row.hash_salt, "pair", &code]);
        self.store
            .start_pairing(self.kind, &hash, expires_at, now)
            .await?;
        self.strangers().new_pairing();
        self.log(
            "ownerlink.pairing_started",
            None,
            None,
            "pairing code issued at the desk",
        )
        .await;
        self.wake();
        Ok(PairingCode { code, expires_at })
    }

    pub async fn cancel_pairing(&self, actor: &Actor) -> LinkResult<()> {
        require_owner(actor)?;
        self.store.clear_pairing(self.kind).await?;
        self.strangers().new_pairing();
        Ok(())
    }

    /// Desk: forget the paired sender. Its buttons stop working at once.
    pub async fn unpair(&self, actor: &Actor) -> LinkResult<()> {
        require_owner(actor)?;
        self.enabled_row().await?;
        self.store.unpair(self.kind, self.clock.now()).await?;
        self.log("ownerlink.unpaired", None, None, "unpaired at the desk")
            .await;
        Ok(())
    }

    /// Anyone may pause: stopping must always be possible.
    pub async fn pause(&self) -> LinkResult<()> {
        self.store
            .set_paused(self.kind, true, self.clock.now())
            .await?;
        self.log("ownerlink.paused", None, None, "paused at the desk")
            .await;
        Ok(())
    }

    /// Resume after a pause or an error (clears the error and retries).
    pub async fn resume(&self, actor: &Actor) -> LinkResult<()> {
        require_owner(actor)?;
        let now = self.clock.now();
        self.store.set_paused(self.kind, false, now).await?;
        self.store.set_error(self.kind, None, now).await?;
        self.log("ownerlink.resumed", None, None, "resumed at the desk")
            .await;
        self.wake();
        Ok(())
    }

    /// Desk: turn the integration off. Needs `confirmed`. Deletes the stored
    /// credential first; if that fails nothing else changes, so a disabled
    /// channel never keeps a credential.
    pub async fn disable(&self, actor: &Actor, confirmed: bool) -> LinkResult<()> {
        require_owner(actor)?;
        if !confirmed {
            return Err(LinkError::NeedsConfirmation);
        }
        self.secrets
            .delete(self.kind.secret_ref())
            .map_err(|_| LinkError::Secret)?;
        self.forget_channel();
        self.store.purge(self.kind).await?;
        self.log(
            "ownerlink.disabled",
            None,
            None,
            "disabled at the desk; credential deleted",
        )
        .await;
        self.wake();
        Ok(())
    }

    /// Desk: queue a test message to the paired sender.
    pub async fn send_test(&self) -> LinkResult<()> {
        if !self.notify(&Notice::Test).await? {
            return Err(LinkError::NotPaired);
        }
        Ok(())
    }

    /// Queue a notice. Returns false (and does nothing) when the channel is
    /// off, paused, in error or not paired. Never makes a network call.
    pub async fn notify(&self, notice: &Notice) -> LinkResult<bool> {
        let Some(row) = self.row().await? else {
            return Ok(false);
        };
        if !row.enabled || row.paused || !row.is_paired() {
            return Ok(false);
        }
        // Discord has no buttons: its message says what to write instead.
        let body = match self.kind {
            ChannelKind::Discord => text::typed_notice_text(notice),
            _ => text::notice_text(notice),
        };
        let now = self.clock.now();
        match notice {
            Notice::Approval(a) | Notice::Reminder { approval: a, .. } => {
                let ok = phone_may_approve(a.risk, a.destructive);
                self.store
                    .enqueue(
                        self.kind,
                        notice.kind(),
                        &body,
                        Some(&a.approval_id),
                        Some(&a.approval_kind),
                        ok,
                        now,
                    )
                    .await?
            }
            _ => {
                self.store
                    .enqueue(self.kind, notice.kind(), &body, None, None, false, now)
                    .await?
            }
        }
        self.wake();
        Ok(true)
    }

    /// The approval was decided at the desk (or withdrawn): void its buttons.
    pub async fn approval_closed(&self, approval_id: &str) -> LinkResult<()> {
        self.store
            .void_approval(approval_id, self.clock.now())
            .await
    }

    /// Newest first.
    pub async fn events(&self, limit: i64) -> LinkResult<Vec<StoredEvent>> {
        self.store.events(self.kind, limit).await
    }

    pub async fn status(&self) -> LinkResult<StatusView> {
        let (name, description) = integration_info(self.kind);
        let row = self.row().await?.filter(|r| r.enabled);
        let now = self.clock.now();
        let pairing = match &row {
            Some(_) => self
                .store
                .pairing(self.kind)
                .await?
                .filter(|p| p.expires_at > now),
            None => None,
        };
        let burnt_at = self.strangers().burnt_at;
        let status = match &row {
            None => IntegrationStatus::NotSetUp,
            Some(r) if r.last_error.is_some() => IntegrationStatus::Error,
            Some(r) if r.paused => IntegrationStatus::Paused,
            Some(r) if r.is_paired() => IntegrationStatus::Paired,
            Some(_) => IntegrationStatus::NotSetUp,
        };
        Ok(StatusView {
            channel: self.kind,
            name,
            description,
            status,
            status_label: status.label(),
            enabled: row.is_some(),
            paired: row.as_ref().is_some_and(ChannelRow::is_paired),
            paused: row.as_ref().is_some_and(|r| r.paused),
            pairing_active: pairing.is_some(),
            pairing_expires_at: pairing.map(|p| p.expires_at),
            pairing_burnt_at: row.as_ref().and(burnt_at),
            paired_at: row.as_ref().and_then(|r| r.paired_at),
            sender_fingerprint: row.as_ref().and_then(|r| {
                r.sender_hash
                    .as_ref()
                    .map(|h| h[..12.min(h.len())].to_string())
            }),
            last_error: row.as_ref().and_then(|r| r.last_error.clone()),
            queued_messages: if row.is_some() {
                self.store.count_pending(self.kind).await?
            } else {
                0
            },
        })
    }

    /// Whether the runner should talk to the network at all.
    pub async fn should_run(&self) -> LinkResult<bool> {
        let Some(row) = self.row().await? else {
            return Ok(false);
        };
        if !row.enabled || row.paused || row.last_error.is_some() {
            return Ok(false);
        }
        if row.is_paired() {
            return Ok(true);
        }
        let now = self.clock.now();
        Ok(self
            .store
            .pairing(self.kind)
            .await?
            .is_some_and(|p| p.expires_at > now))
    }

    /// A credential or ownership problem: stop until the owner acts.
    pub(crate) async fn fail(&self, message: &str) {
        if let Err(e) = self
            .store
            .set_error(self.kind, Some(message), self.clock.now())
            .await
        {
            tracing::error!(error = %e, "owner link error not stored");
        }
        self.forget_channel();
        self.log("ownerlink.error", None, None, message.to_string())
            .await;
    }
}
