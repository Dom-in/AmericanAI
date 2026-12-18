//! The owner's notification preferences, quiet hours, and the clock reading
//! the policy is evaluated at.

use crate::error::{NotifyError, NotifyResult};
use crate::kind::{KindClass, NotifyKind};
use chrono::{DateTime, NaiveDateTime, NaiveTime, TimeZone, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Highest per-kind rate limit the owner can set.
pub const MAX_PER_HOUR: u32 = 120;
/// Longest coalescing window the owner can set.
pub const MAX_COALESCE_SECS: u32 = 3600;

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
    /// No toast for an item whose screen is open in the focused window.
    #[serde(default = "yes")]
    pub suppress_when_focused: bool,
}

fn yes() -> bool {
    true
}

impl Default for NotifyPrefs {
    fn default() -> Self {
        Self {
            enabled: true,
            kinds: BTreeMap::new(),
            quiet_hours: None,
            critical_bypasses_quiet_hours: false,
            suppress_when_focused: true,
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

    pub fn is_quiet(&self, local: NaiveDateTime) -> bool {
        self.quiet_hours.is_some_and(|q| q.contains(local.time()))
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
        assert!(p.enabled && p.suppress_when_focused);
        assert!(!p.critical_bypasses_quiet_hours);
        assert!(p.for_kind(NotifyKind::ToolApproval).toast);
        assert!(!p.for_kind(NotifyKind::TaskCompleted).toast);
        p.validate().unwrap();
    }

    #[test]
    fn round_trips_through_json() {
        let mut p = NotifyPrefs {
            quiet_hours: Some(QuietHours {
                start: NaiveTime::from_hms_opt(22, 0, 0).unwrap(),
                end: NaiveTime::from_hms_opt(7, 0, 0).unwrap(),
            }),
            critical_bypasses_quiet_hours: true,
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
    }
}
