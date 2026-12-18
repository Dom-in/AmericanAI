//! [`Assistant`]: owner turns, delegation, proposals and the pause switch.

mod delegate;
mod proposals;
mod turn;

pub(crate) use delegate::task_link;
pub(crate) use proposals::describe;

use crate::action::clip;
use crate::model::*;
use crate::planning::PlanningDesk;
use crate::store::Store;
use aai_core::id::CompanyId;
use aai_core::{CoreError, CoreResult, EventBus};
use aai_org::OrgService;
use aai_router::Router;
use aai_storage::Db;
use aai_tasks::TaskService;
use chrono::{DateTime, SubsecRound, Utc};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{Mutex, broadcast};

/// A source of the current time, injectable for tests.
pub type Clock = Arc<dyn Fn() -> DateTime<Utc> + Send + Sync>;

/// Settings key of the "pause automatic delegation" switch.
pub const PAUSED_SETTING: &str = "assistant.automatic_paused";

/// The longest owner message the assistant reads.
pub const MAX_OWNER_TEXT: usize = 8_000;

/// Limits and timings. The defaults suit one owner at a desk.
#[derive(Debug, Clone)]
pub struct AssistantConfig {
    /// Owner messages per minute (all conversations) before turns are refused.
    pub max_owner_messages_per_minute: u32,
    /// Delegations per rolling hour before further ones are only proposed.
    pub max_delegations_per_hour: u32,
    /// Most delegations one confirmed split may carry.
    pub max_split: usize,
    /// Earlier messages shown to the model, as fenced data.
    pub history_messages: i64,
    /// How often the follower re-checks every open delegation.
    pub follow_interval: Duration,
    /// How long a planning request may go without a session before the
    /// follower looks for it, and gives up if there is none.
    pub planning_start_grace: Duration,
    /// Output tokens allowed for the model's decision.
    pub max_tokens: u32,
}

impl Default for AssistantConfig {
    fn default() -> Self {
        Self {
            max_owner_messages_per_minute: 12,
            max_delegations_per_hour: 20,
            max_split: 5,
            history_messages: 8,
            follow_interval: Duration::from_secs(30),
            planning_start_grace: Duration::from_secs(30 * 60),
            max_tokens: 1_024,
        }
    }
}

/// The owner's main assistant. Cheap to clone; clones share state.
#[derive(Clone)]
pub struct Assistant {
    pub(crate) inner: Arc<Inner>,
}

pub(crate) struct Inner {
    pub db: Db,
    pub store: Store,
    pub tasks: TaskService,
    pub org: OrgService,
    pub router: Router,
    pub planning: Option<Arc<dyn PlanningDesk>>,
    pub bus: EventBus,
    pub config: AssistantConfig,
    pub clock: Clock,
    pub events: broadcast::Sender<AssistantMessage>,
    /// One owner turn at a time.
    pub turn_lock: Mutex<()>,
    /// One follow-up pass at a time.
    pub follow_lock: Mutex<()>,
    /// Chief-of-staff proposals.
    pub staff: crate::staff::StaffStoreHandle,
    pub staff_limits: crate::staff::StaffLimits,
    /// When each company was last reviewed (rolling day), per process.
    pub staff_reviews: std::sync::Mutex<HashMap<CompanyId, Vec<DateTime<Utc>>>>,
}

/// Builds an [`Assistant`].
pub struct AssistantBuilder {
    db: Db,
    bus: EventBus,
    router: Router,
    tasks: TaskService,
    org: OrgService,
    planning: Option<Arc<dyn PlanningDesk>>,
    config: AssistantConfig,
    clock: Clock,
    staff_limits: crate::staff::StaffLimits,
}

impl AssistantBuilder {
    /// Limits on chief-of-staff proposals and reviews.
    pub fn staff_limits(mut self, limits: crate::staff::StaffLimits) -> Self {
        self.staff_limits = limits;
        self
    }

    /// Enable `start_planning`. Without a desk, planning requests are answered
    /// with a note that planning is unavailable.
    pub fn planning(mut self, desk: Arc<dyn PlanningDesk>) -> Self {
        self.planning = Some(desk);
        self
    }

    pub fn config(mut self, config: AssistantConfig) -> Self {
        self.config = config;
        self
    }

    pub fn clock(mut self, clock: Clock) -> Self {
        self.clock = clock;
        self
    }

    pub fn build(self) -> Assistant {
        let (events, _) = broadcast::channel(256);
        Assistant {
            inner: Arc::new(Inner {
                store: Store::new(self.db.pool().clone()),
                staff: crate::staff::StaffStoreHandle::new(self.db.pool().clone()),
                staff_limits: self.staff_limits,
                staff_reviews: std::sync::Mutex::new(HashMap::new()),
                db: self.db,
                tasks: self.tasks,
                org: self.org,
                router: self.router,
                planning: self.planning,
                bus: self.bus,
                config: self.config,
                clock: self.clock,
                events,
                turn_lock: Mutex::new(()),
                follow_lock: Mutex::new(()),
            }),
        }
    }
}

impl Assistant {
    /// Start building an assistant over the app's shared services. `bus` is
    /// the bus the task engine publishes on (the follower listens to it).
    pub fn builder(
        db: Db,
        bus: EventBus,
        router: Router,
        tasks: TaskService,
        org: OrgService,
    ) -> AssistantBuilder {
        AssistantBuilder {
            db,
            bus,
            router,
            tasks,
            org,
            planning: None,
            config: AssistantConfig::default(),
            clock: Arc::new(aai_core::now),
            staff_limits: crate::staff::StaffLimits::default(),
        }
    }

    pub(crate) fn now(&self) -> DateTime<Utc> {
        (self.inner.clock)().trunc_subsecs(6)
    }

    pub(crate) fn emit(&self, message: &AssistantMessage) {
        let _ = self.inner.events.send(message.clone());
    }

    /// Every message the assistant or the owner writes, as it is written
    /// (owner messages, confirmations, follow-up reports...). For the UI.
    pub fn subscribe(&self) -> broadcast::Receiver<AssistantMessage> {
        self.inner.events.subscribe()
    }

    // --- conversations -------------------------------------------------

    /// The main conversation: the oldest one, created on first use.
    pub async fn main_conversation(&self) -> CoreResult<Conversation> {
        let _turn = self.inner.turn_lock.lock().await;
        match self.inner.store.conversations().await?.into_iter().next() {
            Some(c) => Ok(c),
            None => {
                self.inner
                    .store
                    .create_conversation("Assistant", self.now())
                    .await
            }
        }
    }

    pub async fn create_conversation(&self, title: &str) -> CoreResult<Conversation> {
        let title = title.trim();
        let title = if title.is_empty() { "Assistant" } else { title };
        self.inner
            .store
            .create_conversation(&clip(title, 120), self.now())
            .await
    }

    pub async fn conversations(&self) -> CoreResult<Vec<Conversation>> {
        self.inner.store.conversations().await
    }

    /// The last `limit` messages of a conversation, oldest first.
    pub async fn messages(
        &self,
        conversation: ConversationId,
        limit: u32,
    ) -> CoreResult<Vec<AssistantMessage>> {
        self.require_conversation(conversation).await?;
        self.inner
            .store
            .recent_messages(conversation, i64::from(limit.clamp(1, 1_000)))
            .await
    }

    async fn require_conversation(&self, id: ConversationId) -> CoreResult<Conversation> {
        self.inner
            .store
            .conversation(id)
            .await?
            .ok_or_else(|| CoreError::not_found("assistant conversation", id))
    }

    // --- pause switch --------------------------------------------------

    /// Whether automatic delegation is paused (delegations are only proposed).
    pub async fn paused(&self) -> CoreResult<bool> {
        Ok(self
            .inner
            .db
            .settings()
            .get::<bool>(PAUSED_SETTING)
            .await?
            .unwrap_or(false))
    }

    pub async fn set_paused(&self, paused: bool) -> CoreResult<()> {
        self.inner
            .db
            .settings()
            .set(PAUSED_SETTING, &paused)
            .await?;
        Ok(())
    }

    // --- records -------------------------------------------------------

    /// Delegations, oldest first: only those still followed, or all.
    pub async fn delegations(&self, open_only: bool) -> CoreResult<Vec<Delegation>> {
        self.inner.store.delegations(open_only).await
    }

    /// Proposals waiting for the owner, oldest first.
    pub async fn open_proposals(&self) -> CoreResult<Vec<Proposal>> {
        self.inner.store.open_proposals().await
    }

    /// Proposals oldest first: only the open ones, or all of them with their
    /// decision (`status` confirmed or dismissed, `decided_at`).
    pub async fn proposals(&self, open_only: bool) -> CoreResult<Vec<Proposal>> {
        self.inner.store.proposals(open_only).await
    }

    pub async fn proposal(&self, id: ProposalId) -> CoreResult<Proposal> {
        self.inner
            .store
            .proposal(id)
            .await?
            .ok_or_else(|| CoreError::not_found("assistant proposal", id))
    }
}
