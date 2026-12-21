//! The owner's notification preferences, quiet hours, and the clock reading
//! the policy is evaluated at.

use crate::error::{NotifyError, NotifyResult};
use crate::focus::{DIGEST_INTERVALS, FocusMode};
use crate::kind::{KindClass, NotifyKind};
use chrono::{DateTime, NaiveDateTime, NaiveTime, TimeZone, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Highest per-kind rate limit the owner can set.
pub const MAX_PER_HOUR: u32 = 120;
/// Longest coalescing window the owner can set.
pub const MAX_COALESCE_SECS: u32 = 3600;
/// Longest wait before a reminder the owner can set, in hours.
pub const MAX_REMIND_HOURS: u32 = 72;
/// A decision that has waited this many hours gets a reminder, by default.
pub const DEFAULT_REMIND_HOURS: u32 = 4;
/// The digest interval used until the owner picks one, in minutes.
pub const DEFAULT_DIGEST_MINS: u32 = 30;

/// One instant, read both as UTC (rate limits, coalescing) and as the
/// owner's wall-clock time (quiet hours).
///
/// Build it from `chrono::Local::now()` (or any zoned time) with
/// [`Moment::from_zoned`]: the local reading then follows daylight saving
/// on its own, so quiet hours stay pinned to the wall clock across a DST
/// change while rate limits keep counting real elapsed time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Moment {
    pub utc: DateTime<Utc>,
    pub local: NaiveDateTime,
}

impl Moment {
    pub fn from_zoned<Tz: TimeZone>(t: &DateTime<Tz>) -> Self {
        Self {
            utc: t.with_timezone(&Utc),
            local: t.naive_local(),
        }
    }

    /// The current time in the machine's time zone.
    pub fn now() -> Self {
        Self::from_zoned(&chrono::Local::now())
    }
}

/// A daily wall-clock window in which toasts are held back. Items are not
/// lost: they wait, coalesced, until the window ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuietHours {
    /// Inclusive start, local wall-clock time.
    pub start: NaiveTime,
    /// Exclusive end. May be earlier than `start` (22:00 to 07:00 crosses midnight).
    pub end: NaiveTime,
}

impl QuietHours {
    pub fn contains(&self, local: NaiveTime) -> bool {
        if self.start <= self.end {
            self.start <= local && local < self.end
        } else {
            local >= self.start || local < self.end
        }
    }
}

/// Per-kind settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct KindPrefs {
    /// Raise an OS toast for this kind.
    pub toast: bool,
    /// Toasts of this kind per rolling hour; more are held and coalesced.
    #[serde(default = "default_per_hour")]
    pub max_per_hour: u32,
    /// After a toast of this kind, further items wait this long and then
    /// arrive as one coalesced toast ("3 approvals waiting").
    #[serde(default = "default_coalesce")]
    pub coalesce_secs: u32,
}

fn default_per_hour() -> u32 {
    6
}

fn default_coalesce() -> u32 {
    120
}

/// Everything the owner can configure.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NotifyPrefs {
    /// Master switch for OS toasts.
    #[serde(default = "yes")]
    pub enabled: bool,
    /// Kinds missing from the map use [`NotifyPrefs::default_for`].
    #[serde(default)]
    pub kinds: BTreeMap<NotifyKind, KindPrefs>,
    #[serde(default)]
    pub quiet_hours: Option<QuietHours>,
    /// Critical items (emergency stop, every account failing to sign in)
    /// toast during quiet hours. Off unless the owner turns it on.
    #[serde(default)]
    pub critical_bypasses_quiet_hours: bool,
    /// Approvals ([`NotifyKind::is_approval`]) toast during quiet hours.
    /// Off unless the owner turns it on, so stored preferences keep
    /// holding them until the window ends.
    #[serde(default)]
    pub approvals_bypass_quiet_hours: bool,
    /// No toast for an item whose screen is open in the focused window.
    #[serde(default = "yes")]
    pub suppress_when_focused: bool,
    /// Which items toast at once and which wait for a digest. A new install
    /// starts with [`FocusMode::Digest`]: at once only when the owner has to
    /// decide. Preferences saved before focus mode existed keep working as
    /// they did ([`FocusMode::Off`]) until the owner picks a mode.
    #[serde(default)]
    pub focus: FocusMode,
    /// Minutes between digests in [`FocusMode::Digest`]; one of
    /// [`DIGEST_INTERVALS`].
    #[serde(default = "default_digest_mins")]
    pub digest_every_mins: u32,
    /// Remind the owner of a decision that has waited this many hours, and
    /// again every as many hours while it still waits. `None` turns
    /// reminders off. A reminder never decides anything.
    #[serde(default = "default_remind_hours")]
    pub remind_after_hours: Option<u32>,
    /// A sound with toasts that need the owner or tell of a failure. On,
    /// also for preferences saved before there was a sound.
    #[serde(default = "yes")]
    pub sound: bool,
}

fn yes() -> bool {
    true
}

fn default_digest_mins() -> u32 {
    DEFAULT_DIGEST_MINS
}

fn default_remind_hours() -> Option<u32> {
    Some(DEFAULT_REMIND_HOURS)
}

impl Default for NotifyPrefs {
    fn default() -> Self {
        Self {
            enabled: true,
            kinds: BTreeMap::new(),
            quiet_hours: None,
            critical_bypasses_quiet_hours: false,
            approvals_bypass_quiet_hours: false,
            suppress_when_focused: true,
            focus: FocusMode::Digest,
            digest_every_mins: DEFAULT_DIGEST_MINS,
            remind_after_hours: Some(DEFAULT_REMIND_HOURS),
            sound: true,
        }
    }
}

impl NotifyPrefs {
    /// Built-in defaults: waiting-on-you, problems and critical items toast;
    /// good news and chatty kinds do not.
    pub fn default_for(kind: NotifyKind) -> KindPrefs {
        let toast = matches!(
            kind.class(),
            KindClass::WaitingOnYou | KindClass::Problem | KindClass::Critical
        );
        KindPrefs {
            toast,
            max_per_hour: default_per_hour(),
            coalesce_secs: default_coalesce(),
        }
    }

    /// The effective settings for `kind`. Chatty kinds never toast, whatever is stored.
    pub fn for_kind(&self, kind: NotifyKind) -> KindPrefs {
        let mut k = self
            .kinds
            .get(&kind)
            .copied()
            .unwrap_or_else(|| Self::default_for(kind));
        if kind.is_chatty() {
            k.toast = false;
        }
        k
    }

    /// Whether `kind` goes into the focus-mode digest. Good-news kinds the
    /// owner never set are included (that is what a digest is for); a kind
    /// the owner turned off is not, and chatty kinds never are.
    pub fn in_digest(&self, kind: NotifyKind) -> bool {
        !kind.is_chatty() && self.kinds.get(&kind).is_none_or(|k| k.toast)
    }

    pub fn is_quiet(&self, local: NaiveDateTime) -> bool {
        self.quiet_hours.is_some_and(|q| q.contains(local.time()))
    }

    /// Whether `kind` may toast during quiet hours: critical items and
    /// approvals, each only if the owner turned that on.
    pub fn bypasses_quiet_hours(&self, kind: NotifyKind) -> bool {
        (kind.is_critical() && self.critical_bypasses_quiet_hours)
            || (kind.is_approval() && self.approvals_bypass_quiet_hours)
    }

    /// Quiet hours hold `kind` back at `local`.
    pub fn holds_for_quiet(&self, kind: NotifyKind, local: NaiveDateTime) -> bool {
        self.is_quiet(local) && !self.bypasses_quiet_hours(kind)
    }

    /// Rejects settings the policy cannot honour, so a bad value is reported
    /// when it is saved rather than silently ignored later.
    pub fn validate(&self) -> NotifyResult<()> {
        if let Some(q) = self.quiet_hours
            && q.start == q.end
        {
            return Err(NotifyError::InvalidPrefs(
                "quiet hours start and end must differ".into(),
            ));
        }
        if !DIGEST_INTERVALS.contains(&self.digest_every_mins) {
            return Err(NotifyError::InvalidPrefs(format!(
                "digest_every_mins must be one of {DIGEST_INTERVALS:?}"
            )));
        }
        if let Some(h) = self.remind_after_hours
            && !(1..=MAX_REMIND_HOURS).contains(&h)
        {
            return Err(NotifyError::InvalidPrefs(format!(
                "remind_after_hours must be between 1 and {MAX_REMIND_HOURS}"
            )));
        }
        for (kind, k) in &self.kinds {
            if kind.is_chatty() && k.toast {
                return Err(NotifyError::InvalidPrefs(format!(
                    "{kind:?} is a low-value event and cannot raise a toast"
                )));
            }
            if !(1..=MAX_PER_HOUR).contains(&k.max_per_hour) {
                return Err(NotifyError::InvalidPrefs(format!(
                    "{kind:?}: max_per_hour must be between 1 and {MAX_PER_HOUR}"
                )));
            }
            if k.coalesce_secs > MAX_COALESCE_SECS {
                return Err(NotifyError::InvalidPrefs(format!(
                    "{kind:?}: coalesce_secs must be at most {MAX_COALESCE_SECS}"
                )));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sparse_json_uses_defaults() {
        let p: NotifyPrefs = serde_json::from_str("{}").unwrap();
        assert!(p.enabled && p.suppress_when_focused && p.sound);
        assert!(!p.critical_bypasses_quiet_hours);
        assert!(!p.approvals_bypass_quiet_hours);
        assert!(p.for_kind(NotifyKind::ToolApproval).toast);
        assert!(!p.for_kind(NotifyKind::TaskCompleted).toast);
        assert_eq!(p.focus, FocusMode::Off);
        assert_eq!(p.digest_every_mins, DEFAULT_DIGEST_MINS);
        assert_eq!(p.remind_after_hours, Some(DEFAULT_REMIND_HOURS));
        p.validate().unwrap();
        // Nothing saved at all: decisions at once, the rest in a digest.
        assert_eq!(NotifyPrefs::default().focus, FocusMode::Digest);
        // An explicit null turns reminders off.
        let off: NotifyPrefs = serde_json::from_str(r#"{"remind_after_hours":null}"#).unwrap();
        assert_eq!(off.remind_after_hours, None);
    }

    #[test]
    fn round_trips_through_json() {
        let mut p = NotifyPrefs {
            quiet_hours: Some(QuietHours {
                start: NaiveTime::from_hms_opt(22, 0, 0).unwrap(),
                end: NaiveTime::from_hms_opt(7, 0, 0).unwrap(),
            }),
            critical_bypasses_quiet_hours: true,
            approvals_bypass_quiet_hours: true,
            focus: FocusMode::Digest,
            digest_every_mins: 60,
            remind_after_hours: Some(12),
            sound: false,
            ..Default::default()
        };
        p.kinds.insert(
            NotifyKind::RunFailed,
            KindPrefs {
                toast: false,
                max_per_hour: 2,
                coalesce_secs: 600,
            },
        );
        let back: NotifyPrefs = serde_json::from_str(&serde_json::to_string(&p).unwrap()).unwrap();
        assert_eq!(back, p);
    }

    #[test]
    fn validation_rejects_what_cannot_be_honoured() {
        let chatty = KindPrefs {
            toast: true,
            ..NotifyPrefs::default_for(NotifyKind::AgentResumed)
        };
        let mut p = NotifyPrefs::default();
        p.kinds.insert(NotifyKind::AgentResumed, chatty);
        assert!(p.validate().is_err());
        // Even if stored, a chatty kind never toasts.
        assert!(!p.for_kind(NotifyKind::AgentResumed).toast);

        let mut p = NotifyPrefs::default();
        let mut k = NotifyPrefs::default_for(NotifyKind::Review);
        k.max_per_hour = 0;
        p.kinds.insert(NotifyKind::Review, k);
        assert!(p.validate().is_err());

        let t = NaiveTime::from_hms_opt(8, 0, 0).unwrap();
        let p = NotifyPrefs {
            quiet_hours: Some(QuietHours { start: t, end: t }),
            ..Default::default()
        };
        assert!(p.validate().is_err());

        let p = NotifyPrefs {
            digest_every_mins: 20,
            ..Default::default()
        };
        assert!(p.validate().is_err());
        for h in [0, MAX_REMIND_HOURS + 1] {
            let p = NotifyPrefs {
                remind_after_hours: Some(h),
                ..Default::default()
            };
            assert!(p.validate().is_err(), "{h}");
        }
    }

    #[test]
    fn digest_takes_good_news_unless_turned_off() {
        let mut p = NotifyPrefs::default();
        assert!(p.in_digest(NotifyKind::TaskCompleted));
        assert!(p.in_digest(NotifyKind::RunFailed));
        assert!(!p.in_digest(NotifyKind::Progress));
        p.kinds.insert(
            NotifyKind::TaskCompleted,
            KindPrefs {
                toast: false,
                ..NotifyPrefs::default_for(NotifyKind::TaskCompleted)
            },
        );
        assert!(!p.in_digest(NotifyKind::TaskCompleted));
    }
}
