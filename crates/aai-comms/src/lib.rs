//! AmericanAI internal communication platform and notification system.
//!
//! Two halves share this crate:
//!
//! * [`CommsService`] is how AI employees (and the owner) talk: channels,
//!   direct messages, task discussions, structured work messages, read state,
//!   presence, search, a per-participant inbox, escalation routing and channel
//!   summaries, with a chatter guard that stops agent message loops.
//! * [`NotificationService`] is how the platform tells the human owner that
//!   something needs their attention, honouring their preferences.
//!
//! The crate knows organisational entities only by their typed ids. Facts it
//! needs about the organisation come through the [`Directory`] trait, which
//! the application layer implements.

mod channel;
mod directory;
mod error;
mod guard;
mod message;
pub mod notification;
mod participant;
mod service;
mod summary;

pub use channel::{Channel, ChannelFilter, ChannelKind, ChannelMember, NewChannel};
pub use directory::Directory;
pub use error::{CommsError, CommsResult};
pub use guard::GuardConfig;
pub use message::{
    Announcement, ApprovalDecision, ApprovalRequest, Attachment, AttachmentKind, Blocker,
    CompletionReport, Confidence, Escalation, HandoverNotice, ImplementationNote, Message,
    MessageKind, MessagePage, MessagePayload, NewMessage, Page, ProgressUpdate, Question,
    References, ResearchFinding, ReviewRequest, ReviewResult, SystemNotice, TaskAssignment,
};
pub use notification::{
    Delivery, EntityRefs, KindPreference, NewNotification, Notification, NotificationCursor,
    NotificationFilter, NotificationId, NotificationKind, NotificationPreferences,
    NotificationService, NotifyOutcome, QuietHours, Severity, SuppressReason,
    notification_for_event,
};
pub use participant::Participant;
pub use service::{
    ChannelUnread, Clock, CommsConfig, CommsEvent, CommsService, CommsServiceBuilder,
    DirectSummary, DroppedMention, InboxFilter, InboxItem, InboxReason, LastMessage,
    MentionDropReason, PostOutcome, Presence, PresenceStatus, ReadState, RecordEntry, RecordFilter,
    RecordPage, RecordScope, SearchBackend, SearchQuery, TaskDigest, estimate_tokens,
};
pub use summary::{ChannelSummary, StructuredSummariser, Summariser};
