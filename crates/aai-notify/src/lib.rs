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
//! - **Focus mode** ([`FocusMode`]): decisions, budget stops and critical
//!   items toast at once; the rest is skipped or batched into one digest
//!   every 15, 30 or 60 minutes ([`route`]).
//! - **Reminders:** a decision that has waited a set number of hours gets
//!   a reminder toast ([`NotifyPolicy::remind`]). Nothing ever times out
//!   into an approval or an answer.
//! - **Critical items** (emergency stop, every account failing to sign in)
//!   bypass quiet hours only if the owner enabled that; so do approvals
//!   ([`NotifyKind::is_approval`]), under their own switch.
//! - **Sound:** one for what needs the owner or failed, never in quiet
//!   hours, and one for several at once ([`SoundGate`]).
//! - **Text:** fixed titles; the only untrusted text is the item's title,
//!   sanitised ([`sanitize_title`]).

mod badge;
mod error;
mod focus;
pub mod format;
mod kind;
mod link;
mod policy;
mod prefs;
mod remind;
mod sanitize;
mod sink;
mod sound;
mod store;

pub use badge::{BadgeSuggestion, badge_suggestion};
pub use error::{NotifyError, NotifyResult};
pub use focus::{DIGEST_INTERVALS, FocusMode, Route, route};
pub use format::{Candidate, Toast, ToastPurpose};
pub use kind::{KindClass, NotifyKind};
pub use link::{DeepLink, FocusState, MAX_LINK_ID, Screen};
pub use policy::{
    DEDUPE_SECS, Decision, DigestStatus, DropReason, HoldReason, MAX_HELD_ITEMS, NotifyPolicy,
    RATE_WINDOW_SECS,
};
pub use prefs::{
    DEFAULT_DIGEST_MINS, DEFAULT_REMIND_HOURS, KindPrefs, MAX_COALESCE_SECS, MAX_PER_HOUR,
    MAX_REMIND_HOURS, Moment, NotifyPrefs, QuietHours,
};
pub use remind::Waiting;
pub use sanitize::{MAX_TITLE_CHARS, sanitize_title, truncate};
pub use sink::{MemorySink, MemoryState, NotificationSink, deliver_all};
pub use sound::{SOUND_GAP_SECS, SoundGate, worth_a_sound};
pub use store::{PREFS_KEY, load_prefs, save_prefs};
