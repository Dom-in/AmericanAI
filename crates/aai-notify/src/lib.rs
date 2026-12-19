//! OS notifications for the owner: which "waiting on you" items raise a
//! desktop toast, when, and how they are worded.
//!
//! This is a policy-and-formatting layer. It never shows anything itself:
//! [`NotifyPolicy`] decides, [`format`] words the toast, and a
//! [`NotificationSink`] (in the app, tauri-plugin-notification) shows it.
//! See `WIRING.md` for how events reach it.
//!
//! - **Which kinds:** per-kind toggles ([`NotifyPrefs::kinds`]); chatty
//!   kinds ([`KindClass::Chatty`]) never toast.
//! - **Quiet hours:** a wall-clock window, which may cross midnight;
//!   items are held and released, coalesced, when it ends.
//! - **Focus:** no toast for an item whose screen is open in the focused window.
//! - **Rate limits and coalescing:** per kind; extra items become one
//!   "3 approvals waiting" toast.
//! - **Critical items** (emergency stop, every account failing to sign in)
//!   bypass quiet hours only if the owner enabled that.
//! - **Text:** fixed titles; the only untrusted text is the item's title,
//!   sanitised ([`sanitize_title`]).

mod badge;
mod error;
pub mod format;
mod kind;
mod link;
mod policy;
mod prefs;
mod sanitize;
mod sink;
mod store;

pub use badge::{BadgeSuggestion, badge_suggestion};
pub use error::{NotifyError, NotifyResult};
pub use format::{Candidate, Toast};
pub use kind::{KindClass, NotifyKind};
pub use link::{DeepLink, FocusState, MAX_LINK_ID, Screen};
pub use policy::{
    DEDUPE_SECS, Decision, DropReason, HoldReason, MAX_HELD_ITEMS, NotifyPolicy, RATE_WINDOW_SECS,
};
pub use prefs::{KindPrefs, MAX_COALESCE_SECS, MAX_PER_HOUR, Moment, NotifyPrefs, QuietHours};
pub use sanitize::{MAX_TITLE_CHARS, sanitize_title, truncate};
pub use sink::{MemorySink, MemoryState, NotificationSink, deliver_all};
pub use store::{PREFS_KEY, load_prefs, save_prefs};
