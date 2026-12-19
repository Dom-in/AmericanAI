//! Notifications for the human owner.
//!
//! These are distinct from agent messages: a notification tells the user that
//! something happened which they may want to look at. Subsystems either call
//! [`NotificationService::notify`] directly or let the service translate bus
//! events through [`notification_for_event`].

mod mapping;
mod model;
mod preferences;
mod service;

pub use mapping::notification_for_event;
pub use model::{
    EntityRefs, NewNotification, Notification, NotificationCursor, NotificationFilter,
    NotificationId, NotificationKind, Severity,
};
pub use preferences::{KindPreference, NotificationPreferences, QuietHours};
pub use service::{Delivery, NotificationService, NotifyOutcome, PREFERENCES_KEY, SuppressReason};
