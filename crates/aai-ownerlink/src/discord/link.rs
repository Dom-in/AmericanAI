//! [`DiscordLink`]: the state of the Discord bot and what the owner does
//! with it at the desk. Everybody on the list acts as the owner, so every
//! change of who is heard or where answers go needs the owner, signed in at
//! the desk. Pausing, and keeping answers out of a channel, stay open to
//! everyone: taking exposure away must always be possible.

use super::rest::{DiscordFactory, DiscordRest};
use super::store::{Ask, Bot, Channel, DiscordStore, Person};
use super::{ChatCommands, parse_id};
use crate::error::{ChannelError, LinkError, LinkResult};
use crate::hooks::Hooks;
use crate::link::{LinkConfig, OwnerLink, require_owner};
use crate::model::{ChannelKind, PairingCode};
use crate::store::StoredEvent;
use crate::text;
use aai_gateway::SecretStore;
use aai_security::{Actor, Clock};
use chrono::{DateTime, Utc};
use serde::Serialize;
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use tokio::sync::{Notify, watch};

const MAX_PEOPLE: usize = 10;
const MAX_CHANNELS: usize = 20;
/// View channels (1 << 10) and send messages (1 << 11), nothing more.
const BOT_PERMISSIONS: u64 = (1 << 10) | (1 << 11);

/// For the desk. Never the token, a digest or a direct-message id.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DiscordStatus {
    pub enabled: bool,
    pub paused: bool,
    /// Connected to Discord right now.
    pub online: bool,
    pub last_error: Option<String>,
    pub bot: Option<Bot>,
    /// Discord's page that adds the bot to a server, asking for as little as
    /// it needs.
    pub invite_url: Option<String>,
    pub people: Vec<Person>,
    pub channels: Vec<Channel>,
    pub pairing_active: bool,
    pub pairing_expires_at: Option<DateTime<Utc>>,
    pub pairing_burnt_at: Option<DateTime<Utc>>,
    pub queued_messages: i64,
    /// The account that may decide approvals in its direct messages. `None`
    /// (the default): approvals are decided only in the app.
    pub approver: Option<String>,
}

pub struct DiscordLink {
    pub(super) base: OwnerLink,
    pub(super) store: DiscordStore,
    pub(super) commands: Arc<dyn ChatCommands>,
    factory: Arc<DiscordFactory>,
    secrets: Arc<dyn SecretStore>,
    rest: Mutex<Option<Arc<DiscordRest>>>,
    /// Bumped at every change at the desk; the connection looks again.
    changed: watch::Sender<u64>,
    pub(super) outbox: Notify,
    online: AtomicBool,
    /// When each person's recent commands came.
    pub(super) pace: Mutex<HashMap<String, VecDeque<DateTime<Utc>>>>,
}

impl DiscordLink {
    pub fn new(
        pool: sqlx::SqlitePool,
        secrets: Arc<dyn SecretStore>,
        factory: Arc<DiscordFactory>,
        hooks: Hooks,
        commands: Arc<dyn ChatCommands>,
        clock: Arc<dyn Clock>,
        cfg: LinkConfig,
    ) -> Self {
        Self {
            base: OwnerLink::new(
                pool.clone(),
                secrets.clone(),
                factory.clone(),
                hooks,
                clock,
                cfg,
            ),
            store: DiscordStore::new(pool),
            commands,
            factory,
            secrets,
            rest: Mutex::new(None),
            changed: watch::channel(0).0,
            outbox: Notify::new(),
            online: AtomicBool::new(false),
            pace: Mutex::new(HashMap::new()),
        }
    }

    pub(super) fn now(&self) -> DateTime<Utc> {
        self.base.clock().now()
    }

    pub(super) fn changes(&self) -> watch::Receiver<u64> {
        self.changed.subscribe()
    }

    pub(super) fn bump(&self) {
        self.changed.send_modify(|n| *n = n.wrapping_add(1));
        self.outbox.notify_one();
    }

    pub(super) fn set_online(&self, online: bool) {
        self.online.store(online, Ordering::SeqCst);
    }

    /// The same digest everywhere for one account.
    fn digest_of(&self, salt: &str, user_id: &str) -> String {
        self.base.sender_hash(salt, user_id, user_id)
    }

    pub(super) async fn stranger_digest(&self, user_id: &str) -> LinkResult<String> {
        let row = self.base.row().await?.ok_or(LinkError::NotSetUp)?;
        Ok(self.digest_of(&row.hash_salt, user_id))
    }

    /// Set up, not paused, no error.
    pub(super) async fn is_on(&self) -> LinkResult<bool> {
        let row = self.base.row().await?;
        Ok(row.is_some_and(|r| r.enabled && !r.paused && r.last_error.is_none()))
    }

    pub(super) async fn pairing_is_live(&self) -> LinkResult<bool> {
        let pairing = self.base.store().pairing(ChannelKind::Discord).await?;
        Ok(pairing.is_some_and(|p| p.expires_at > self.now()))
    }

    /// Whether to be connected at all: not before somebody is paired or
    /// about to be.
    pub async fn should_run(&self) -> LinkResult<bool> {
        if !self.is_on().await? || self.store.bot().await?.is_none() {
            return Ok(false);
        }
        let paired = self
            .store
            .people()
            .await?
            .iter()
            .any(|p| p.paired_at.is_some());
        Ok(paired || self.pairing_is_live().await?)
    }

    pub(super) fn connected_rest(&self) -> LinkResult<Arc<DiscordRest>> {
        let mut slot = self.rest.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(r) = slot.as_ref() {
            return Ok(r.clone());
        }
        let token = self
            .secrets
            .get(ChannelKind::Discord.secret_ref())
            .map_err(|_| LinkError::Secret)?
            .ok_or(LinkError::NotSetUp)?;
        let rest = self.factory.rest(&token)?;
        *slot = Some(rest.clone());
        Ok(rest)
    }

    fn forget_rest(&self) {
        *self.rest.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }

    /// Honour a wait, stop on a refused token.
    pub(super) async fn failed(&self, e: ChannelError) -> LinkError {
        if e == ChannelError::Unauthorized {
            self.forget_rest();
        }
        self.base.channel_failed(e).await
    }

    /// Stop until the owner acts.
    pub(super) async fn give_up(&self, why: &str) {
        self.forget_rest();
        self.base.fail(why).await;
    }

    // ---- at the desk -----------------------------------------------------

    pub async fn status(&self) -> LinkResult<DiscordStatus> {
        let s = self.base.status().await?;
        let bot = self.store.bot().await?;
        let invite_url = bot.as_ref().map(|b| {
            format!(
                "https://discord.com/oauth2/authorize?client_id={}&scope=bot&permissions={BOT_PERMISSIONS}",
                b.application_id
            )
        });
        Ok(DiscordStatus {
            enabled: s.enabled,
            paused: s.paused,
            online: self.online.load(Ordering::SeqCst),
            last_error: s.last_error,
            bot,
            invite_url,
            people: self.store.people().await?,
            channels: self.store.channels().await?,
            pairing_active: s.pairing_active,
            pairing_expires_at: s.pairing_expires_at,
            pairing_burnt_at: s.pairing_burnt_at,
            queued_messages: self.store.count_unsent().await?,
            approver: self.approver().await?.map(|p| p.user_id),
        })
    }

    /// Check the token with Discord and keep it in the credential store.
    /// Everybody has to pair again.
    pub async fn set_up(&self, actor: &Actor, token: &str) -> LinkResult<()> {
        require_owner(actor)?;
        let token = token.trim();
        let rest = self.factory.rest(token).map_err(refused)?;
        let bot = rest.bot().await.map_err(refused)?;
        self.store.forget_bot().await?;
        self.forget_rest();
        self.base.enable(actor, token).await?;
        let row = self.base.row().await?.ok_or(LinkError::NotSetUp)?;
        for p in self.store.people().await? {
            let hash = self.digest_of(&row.hash_salt, &p.user_id);
            self.store.set_sender_hash(&p.user_id, &hash).await?;
        }
        self.store.set_bot(&bot).await?;
        self.bump();
        Ok(())
    }

    async fn log(&self, kind: &'static str, sender: Option<&str>, detail: impl Into<String>) {
        self.base.log(kind, sender, None, detail).await;
    }

    /// Put an account on the list. It is heard only once it has paired.
    pub async fn add_person(&self, actor: &Actor, user_id: &str, label: &str) -> LinkResult<()> {
        require_owner(actor)?;
        let row = self.base.row().await?.filter(|r| r.enabled);
        let row = row.ok_or(LinkError::NotSetUp)?;
        let user_id = user_id.trim();
        if parse_id(user_id).is_none() {
            return Err(LinkError::Invalid(
                "a Discord user ID is a number of 17 to 19 digits, not a name".into(),
            ));
        }
        if self
            .store
            .bot()
            .await?
            .is_some_and(|b| b.bot_user_id == user_id || b.application_id == user_id)
        {
            return Err(LinkError::Invalid(
                "that is the ID of the bot itself; copy the ID of your own account".into(),
            ));
        }
        if self.store.people().await?.len() >= MAX_PEOPLE {
            return Err(LinkError::Invalid(format!(
                "at most {MAX_PEOPLE} accounts can be on the list"
            )));
        }
        let hash = self.digest_of(&row.hash_salt, user_id);
        let label = text::clean(label, 60);
        if !self
            .store
            .add_person(user_id, &label, &hash, self.now())
            .await?
        {
            return Err(LinkError::Invalid("that ID is already on the list".into()));
        }
        self.log(
            "ownerlink.person_added",
            Some(&hash),
            "a Discord account was put on the list at the desk; not paired yet",
        )
        .await;
        Ok(())
    }

    /// Works at once, also for a message being handled.
    pub async fn remove_person(&self, actor: &Actor, user_id: &str) -> LinkResult<()> {
        require_owner(actor)?;
        let hash = self.store.person(user_id).await?.map(|p| p.sender_hash);
        self.forget_approver(user_id).await?;
        if self.store.remove_person(user_id).await? {
            self.log(
                "ownerlink.person_removed",
                hash.as_deref(),
                "a Discord account was taken off the list at the desk",
            )
            .await;
        }
        self.bump();
        Ok(())
    }

    /// Show a one-time code. Any account on the list may send it.
    pub async fn begin_pairing(&self, actor: &Actor) -> LinkResult<PairingCode> {
        require_owner(actor)?;
        let people = self.store.people().await?;
        if !people.iter().any(|p| p.paired_at.is_none()) {
            return Err(LinkError::Invalid(
                "put the ID of your Discord account on the list first".into(),
            ));
        }
        let code = self.base.begin_pairing(actor).await?;
        self.bump();
        Ok(code)
    }

    pub async fn cancel_pairing(&self, actor: &Actor) -> LinkResult<()> {
        self.base.cancel_pairing(actor).await?;
        self.bump();
        Ok(())
    }

    /// Allow the bot in a channel it can see. Details start off.
    pub async fn add_channel(&self, actor: &Actor, channel_id: &str) -> LinkResult<()> {
        require_owner(actor)?;
        if !self.is_on().await? {
            return Err(LinkError::NotSetUp);
        }
        let id = parse_id(channel_id.trim()).ok_or_else(|| {
            LinkError::Invalid("a Discord channel ID is a number of 17 to 19 digits".into())
        })?;
        if self.store.channels().await?.len() >= MAX_CHANNELS {
            return Err(LinkError::Invalid(format!(
                "at most {MAX_CHANNELS} channels can be chosen"
            )));
        }
        let channel = match self.connected_rest()?.text_channel(id).await {
            Ok(c) => c,
            Err(ChannelError::Rejected(why)) => {
                return Err(LinkError::Invalid(format!(
                    "the bot cannot use that channel: {why}. Add the bot to the server first"
                )));
            }
            Err(e) => return Err(self.failed(e).await),
        };
        if !self.store.add_channel(&channel, self.now()).await? {
            return Err(LinkError::Invalid("that channel is already chosen".into()));
        }
        let detail = format!("the bot may be mentioned in channel {}", channel.channel_id);
        self.log("ownerlink.channel_added", None, detail).await;
        self.bump();
        Ok(())
    }

    /// Whether answers go into the channel, for everyone there to read.
    /// Switching it off needs nobody's session.
    pub async fn set_channel_details(
        &self,
        actor: &Actor,
        channel_id: &str,
        details: bool,
    ) -> LinkResult<()> {
        if details {
            require_owner(actor)?;
        }
        if !self.store.set_details(channel_id, details).await? {
            return Err(LinkError::Invalid("that channel is not chosen".into()));
        }
        let what = if details {
            "in the channel"
        } else {
            "as direct messages"
        };
        let detail = format!("answers for channel {channel_id} are now sent {what}");
        self.log("ownerlink.channel_changed", None, detail).await;
        Ok(())
    }

    pub async fn remove_channel(&self, actor: &Actor, channel_id: &str) -> LinkResult<()> {
        require_owner(actor)?;
        if self.store.remove_channel(channel_id).await? {
            let detail = format!("the bot no longer listens in channel {channel_id}");
            self.log("ownerlink.channel_removed", None, detail).await;
        }
        self.bump();
        Ok(())
    }

    pub async fn pause(&self) -> LinkResult<()> {
        self.base.pause().await?;
        self.bump();
        Ok(())
    }

    pub async fn resume(&self, actor: &Actor) -> LinkResult<()> {
        self.base.resume(actor).await?;
        self.bump();
        Ok(())
    }

    /// Delete the token first, then everything else.
    pub async fn disable(&self, actor: &Actor, confirmed: bool) -> LinkResult<()> {
        self.base.disable(actor, confirmed).await?;
        self.forget_rest();
        self.store.purge().await?;
        self.bump();
        Ok(())
    }

    /// Newest first.
    pub async fn events(&self, limit: i64) -> LinkResult<Vec<StoredEvent>> {
        self.base.events(limit).await
    }

    /// Messages to employees that came from Discord and wait for an answer.
    pub async fn asks(&self) -> LinkResult<Vec<Ask>> {
        self.store.asks().await
    }
}

/// A refused or mistyped token is a problem with the input.
fn refused(e: ChannelError) -> LinkError {
    match e {
        ChannelError::Unauthorized => LinkError::Invalid("the bot token was refused".into()),
        ChannelError::Rejected(why) => LinkError::Invalid(why),
        other => LinkError::Channel(other),
    }
}
