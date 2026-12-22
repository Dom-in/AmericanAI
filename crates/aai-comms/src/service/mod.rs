//! [`CommsService`]: the validated API over channels, messages, read state,
//! presence, search, the inbox and channel summaries.
//!
//! Access model, enforced on every call that names a participant:
//!
//! * the **owner** can read every channel and post everywhere except into a
//!   direct channel they are not one of the two members of;
//! * the **system** can read and post everywhere except foreign direct channels;
//! * an **employee** must be a member, except that a task discussion is open
//!   to every employee *of the task's company* (joining happens automatically
//!   on first post) and closed to everyone else, and posting announcements
//!   needs the directory's `can_announce`.
//!
//! The company of an employee or a task comes from the [`Directory`] and,
//! when the directory does not know, from the shared `employees` / `tasks`
//! tables (read only; this crate does not depend on the org or task crates).
//! When it cannot be determined the employee is refused: the company
//! boundary fails closed.

mod channels;
mod directs;
mod discussion;
mod inbox;
mod messages;
mod presence;
mod read_state;
mod record;
mod search;
mod summaries;

pub use directs::{DirectSummary, LastMessage};
pub use discussion::{TaskDigest, estimate_tokens};
pub use inbox::{
    DroppedMention, InboxFilter, InboxItem, InboxReason, MentionDropReason, PostOutcome,
};
pub use presence::{Presence, PresenceStatus};
pub use read_state::{ChannelUnread, ReadState};
pub use record::{RecordEntry, RecordFilter, RecordPage, RecordScope};
pub use search::{SearchBackend, SearchQuery};

use crate::channel::{Channel, ChannelKind};
use crate::directory::Directory;
use crate::error::{CommsError, CommsResult};
use crate::guard::GuardConfig;
use crate::message::Message;
use crate::participant::Participant;
use crate::summary::{StructuredSummariser, Summariser};
use aai_core::EventBus;
use aai_core::id::{ChannelId, CompanyId, EmployeeId, MessageId, TaskId};
use aai_storage::Db;
use chrono::{DateTime, Utc};
use sqlx::SqlitePool;
use std::sync::Arc;
use tokio::sync::{OnceCell, broadcast};

/// Source of "now". Injected so time-window behaviour is testable.
pub type Clock = Arc<dyn Fn() -> DateTime<Utc> + Send + Sync>;

#[derive(Debug, Clone)]
pub struct CommsConfig {
    /// Chatter guard applied to channels without their own override.
    pub guard: GuardConfig,
    /// Longest accepted message body, in characters.
    pub max_body_chars: usize,
    /// Most attachments on one message.
    pub max_attachments: usize,
    /// Use LIKE matching even when the FTS5 index exists. For diagnostics and tests.
    pub force_like_search: bool,
}

impl Default for CommsConfig {
    fn default() -> Self {
        Self {
            guard: GuardConfig::default(),
            max_body_chars: 32_000,
            max_attachments: 32,
            force_like_search: false,
        }
    }
}

/// Live change feed for UIs and agent wake-ups. This is an in-process
/// broadcast separate from the core event bus, because the core `EventKind`
/// enum has no message-level variants.
#[derive(Debug, Clone)]
pub enum CommsEvent {
    MessagePosted(Message),
    MessageEdited(Message),
    MessageDeleted {
        channel_id: ChannelId,
        message_id: MessageId,
    },
    ChannelCreated(Channel),
    ChannelUpdated(Channel),
    InboxItemAdded(InboxItem),
    PresenceChanged(Presence),
}

pub struct CommsServiceBuilder {
    db: Db,
    bus: EventBus,
    directory: Arc<dyn Directory>,
    summariser: Arc<dyn Summariser>,
    config: CommsConfig,
    clock: Clock,
}

impl CommsServiceBuilder {
    pub fn config(mut self, config: CommsConfig) -> Self {
        self.config = config;
        self
    }

    /// Replace the deterministic default summariser, typically with a model-backed one.
    pub fn summariser(mut self, summariser: Arc<dyn Summariser>) -> Self {
        self.summariser = summariser;
        self
    }

    pub fn clock(mut self, clock: Clock) -> Self {
        self.clock = clock;
        self
    }

    pub fn build(self) -> CommsService {
        let (live, _) = broadcast::channel(512);
        CommsService {
            inner: Arc::new(Inner {
                db: self.db,
                bus: self.bus,
                directory: self.directory,
                summariser: self.summariser,
                config: self.config,
                clock: self.clock,
                write_lock: tokio::sync::Mutex::new(()),
                live,
                fts_available: OnceCell::new(),
            }),
        }
    }
}

#[derive(Clone)]
pub struct CommsService {
    inner: Arc<Inner>,
}

struct Inner {
    db: Db,
    bus: EventBus,
    directory: Arc<dyn Directory>,
    summariser: Arc<dyn Summariser>,
    config: CommsConfig,
    clock: Clock,
    /// Serialises check-then-write sequences (get-or-create, chatter guard).
    write_lock: tokio::sync::Mutex<()>,
    live: broadcast::Sender<CommsEvent>,
    fts_available: OnceCell<bool>,
}

impl CommsService {
    /// A service with default configuration, the structured (non-LLM)
    /// summariser and the system clock.
    pub fn new(db: Db, bus: EventBus, directory: Arc<dyn Directory>) -> Self {
        Self::builder(db, bus, directory).build()
    }

    pub fn builder(db: Db, bus: EventBus, directory: Arc<dyn Directory>) -> CommsServiceBuilder {
        CommsServiceBuilder {
            db,
            bus,
            directory,
            summariser: Arc::new(StructuredSummariser),
            config: CommsConfig::default(),
            clock: Arc::new(aai_core::now),
        }
    }

    /// Subscribe to live message, channel, inbox and presence changes.
    pub fn subscribe(&self) -> broadcast::Receiver<CommsEvent> {
        self.inner.live.subscribe()
    }

    pub fn config(&self) -> &CommsConfig {
        &self.inner.config
    }

    pub(crate) fn pool(&self) -> &SqlitePool {
        self.inner.db.pool()
    }

    pub(crate) fn bus(&self) -> &EventBus {
        &self.inner.bus
    }

    pub(crate) fn directory(&self) -> &dyn Directory {
        self.inner.directory.as_ref()
    }

    pub(crate) fn summariser(&self) -> &dyn Summariser {
        self.inner.summariser.as_ref()
    }

    pub(crate) fn now(&self) -> DateTime<Utc> {
        (self.inner.clock)()
    }

    pub(crate) async fn lock(&self) -> tokio::sync::MutexGuard<'_, ()> {
        self.inner.write_lock.lock().await
    }

    /// Having no live subscribers is normal.
    pub(crate) fn emit(&self, event: CommsEvent) {
        let _ = self.inner.live.send(event);
    }

    pub(crate) fn fts_cell(&self) -> &OnceCell<bool> {
        &self.inner.fts_available
    }

    // ---- access rules ---------------------------------------------------

    /// Whether `who` may read `channel`.
    pub(crate) async fn ensure_can_read(
        &self,
        channel: &Channel,
        who: Participant,
    ) -> CommsResult<()> {
        match (who, channel.kind) {
            (Participant::Owner | Participant::System, _) => Ok(()),
            (Participant::Employee(e), ChannelKind::Task(task)) => {
                self.ensure_in_task_company(channel, task, e).await
            }
            (Participant::Employee(_) | Participant::Person(_), _) => {
                self.ensure_member(channel.id, who).await
            }
        }
    }

    /// Whether `who` may post in `channel` (archival is checked separately).
    pub(crate) async fn ensure_can_post(
        &self,
        channel: &Channel,
        who: Participant,
    ) -> CommsResult<()> {
        match (channel.kind, who) {
            (ChannelKind::Task(_), Participant::Owner | Participant::System) => Ok(()),
            (ChannelKind::Task(task), Participant::Employee(e)) => {
                self.ensure_in_task_company(channel, task, e).await
            }
            // A private conversation stays between its two members, whoever asks.
            (ChannelKind::Direct, _) => self.ensure_member(channel.id, who).await,
            (_, Participant::Owner | Participant::System) => Ok(()),
            (ChannelKind::Announcements, Participant::Employee(e)) => {
                self.ensure_can_announce(channel, e).await
            }
            (_, Participant::Employee(_) | Participant::Person(_)) => {
                self.ensure_member(channel.id, who).await
            }
        }
    }

    /// A task discussion is open to the employees of the task's company only.
    /// The company is the channel's own, or (for a discussion recorded
    /// without one) the task's. Unknown on either side means no.
    async fn ensure_in_task_company(
        &self,
        channel: &Channel,
        task: TaskId,
        employee: EmployeeId,
    ) -> CommsResult<()> {
        let company = match channel.company_id {
            Some(c) => Some(c),
            None => self.task_company(task).await?,
        };
        let Some(company) = company else {
            return Err(CommsError::PermissionDenied(format!(
                "the discussion of task {task} belongs to no known company; employees cannot use it"
            )));
        };
        if self.employee_company(employee).await? == Some(company) {
            Ok(())
        } else {
            Err(CommsError::PermissionDenied(format!(
                "employee {employee} does not belong to the company of task {task}"
            )))
        }
    }

    /// The company an employee belongs to, if known.
    pub(crate) async fn employee_company(
        &self,
        employee: EmployeeId,
    ) -> CommsResult<Option<CompanyId>> {
        if let Some(company) = self.directory().employee_company(employee).await? {
            return Ok(Some(company));
        }
        let row: Option<(String,)> =
            sqlx::query_as("SELECT company_id FROM employees WHERE id = ?")
                .bind(employee.to_string())
                .fetch_optional(self.pool())
                .await?;
        row.map(|(c,)| parse_id("company id", &c)).transpose()
    }

    /// The company a task belongs to, if known.
    pub(crate) async fn task_company(&self, task: TaskId) -> CommsResult<Option<CompanyId>> {
        if let Some(company) = self.directory().task_company(task).await? {
            return Ok(Some(company));
        }
        let row: Option<(String,)> = sqlx::query_as("SELECT company_id FROM tasks WHERE id = ?")
            .bind(task.to_string())
            .fetch_optional(self.pool())
            .await?;
        row.map(|(c,)| parse_id("company id", &c)).transpose()
    }

    async fn ensure_can_announce(
        &self,
        channel: &Channel,
        employee: EmployeeId,
    ) -> CommsResult<()> {
        let company = channel.company_id.ok_or_else(|| {
            CommsError::corrupt(format!(
                "announcements channel {} without company",
                channel.id
            ))
        })?;
        if self.directory().can_announce(employee, company).await? {
            Ok(())
        } else {
            Err(CommsError::PermissionDenied(format!(
                "employee {employee} may not post company announcements"
            )))
        }
    }

    pub(crate) async fn ensure_member(
        &self,
        channel: ChannelId,
        who: Participant,
    ) -> CommsResult<()> {
        if self.is_member(channel, who).await? {
            Ok(())
        } else {
            Err(CommsError::NotAMember {
                participant: who,
                channel,
            })
        }
    }
}

/// Parse an id column, reporting corruption instead of defaulting.
pub(crate) fn parse_id<T: std::str::FromStr>(what: &str, raw: &str) -> CommsResult<T> {
    raw.parse()
        .map_err(|_| CommsError::corrupt(format!("{what} {raw:?}")))
}

pub(crate) fn parse_opt_ts(raw: Option<String>) -> CommsResult<Option<DateTime<Utc>>> {
    Ok(raw.as_deref().map(aai_storage::parse_ts).transpose()?)
}

/// Counts come back from SQLite as i64 and are never negative.
pub(crate) fn count_u64(n: i64) -> u64 {
    u64::try_from(n).unwrap_or(0)
}
