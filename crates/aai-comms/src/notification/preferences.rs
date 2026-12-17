//! What the user wants to be told about, and how loudly.

use super::model::{NotificationKind, Severity};
use chrono::{DateTime, Duration, NaiveTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct KindPreference {
    /// Disabled kinds are not recorded at all.
    pub enabled: bool,
    /// Per-kind floor, applied in addition to the global minimum.
    #[serde(default)]
    pub min_severity: Option<Severity>,
    /// Whether the desktop app should also raise an OS toast for this kind.
    /// This crate only reports the decision; showing the toast is the app's job.
    pub toast: bool,
}

/// A daily window in the user's local time during which toasts are held back.
/// Notifications are still recorded so nothing is lost.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuietHours {
    /// Inclusive start, local time.
    pub start: NaiveTime,
    /// Exclusive end, local time. A window may wrap midnight (22:00-07:00).
    pub end: NaiveTime,
    /// The user's offset from UTC in minutes (east positive), supplied by the desktop app.
    pub utc_offset_minutes: i32,
}

impl QuietHours {
    /// Whether `now` falls inside the window. `start == end` is an empty window.
    pub fn contains(&self, now: DateTime<Utc>) -> bool {
        let local =
            (now + Duration::minutes(i64::from(self.utc_offset_minutes.clamp(-1440, 1440)))).time();
        if self.start <= self.end {
            self.start <= local && local < self.end
        } else {
            local >= self.start || local < self.end
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NotificationPreferences {
    /// Notifications below this severity are not recorded.
    #[serde(default)]
    pub min_severity: Severity,
    /// Per-kind settings. Kinds missing from the map use [`Self::default_for`].
    #[serde(default)]
    pub kinds: BTreeMap<NotificationKind, KindPreference>,
    #[serde(default)]
    pub quiet_hours: Option<QuietHours>,
    /// Critical notifications raise a toast even during quiet hours.
    #[serde(default = "yes")]
    pub critical_breaks_quiet_hours: bool,
    /// Notifications with the same de-duplication key within this many
    /// seconds collapse into the first one. `0` disables de-duplication.
    #[serde(default = "default_dedupe_window")]
    pub dedupe_window_secs: u64,
}

fn yes() -> bool {
    true
}

fn default_dedupe_window() -> u64 {
    600
}

impl Default for NotificationPreferences {
    fn default() -> Self {
        Self {
            min_severity: Severity::Info,
            kinds: NotificationKind::ALL
                .into_iter()
                .map(|k| (k, Self::default_for(k)))
                .collect(),
            quiet_hours: None,
            critical_breaks_quiet_hours: true,
            dedupe_window_secs: default_dedupe_window(),
        }
    }
}

impl NotificationPreferences {
    /// Built-in default for a kind: everything is recorded; kinds that need
    /// the user's attention or mark an achievement also toast.
    pub fn default_for(kind: NotificationKind) -> KindPreference {
        use NotificationKind::*;
        let toast = match kind {
            TaskCompleted | MilestoneReached | AgentBlocked | AgentFailed | ApprovalNeeded
            | UsageLimitReached | DepartmentBehind | CriticalIssue => true,
            AgentSwitchedProvider | AgentResumed | SystemNotice => false,
        };
        KindPreference {
            enabled: true,
            min_severity: None,
            toast,
        }
    }

    /// The effective preference for a kind.
    pub fn for_kind(&self, kind: NotificationKind) -> KindPreference {
        self.kinds
            .get(&kind)
            .copied()
            .unwrap_or_else(|| Self::default_for(kind))
    }

    /// The severity floor for a kind: the stricter of the global and per-kind minimum.
    pub fn effective_min_severity(&self, kind: NotificationKind) -> Severity {
        self.for_kind(kind)
            .min_severity
            .map_or(self.min_severity, |k| k.max(self.min_severity))
    }

    /// Whether a recorded notification should also raise an OS toast at `now`.
    pub fn should_toast(
        &self,
        kind: NotificationKind,
        severity: Severity,
        now: DateTime<Utc>,
    ) -> bool {
        if !self.for_kind(kind).toast {
            return false;
        }
        let quiet = self.quiet_hours.is_some_and(|q| q.contains(now));
        !quiet || (severity == Severity::Critical && self.critical_breaks_quiet_hours)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn at(h: u32, m: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 3, 10, h, m, 0).unwrap()
    }

    fn t(h: u32, m: u32) -> NaiveTime {
        NaiveTime::from_hms_opt(h, m, 0).unwrap()
    }

    #[test]
    fn same_day_window() {
        let q = QuietHours {
            start: t(9, 0),
            end: t(17, 0),
            utc_offset_minutes: 0,
        };
        assert!(q.contains(at(9, 0)));
        assert!(q.contains(at(16, 59)));
        assert!(!q.contains(at(17, 0)));
        assert!(!q.contains(at(8, 59)));
    }

    #[test]
    fn window_wrapping_midnight() {
        let q = QuietHours {
            start: t(22, 0),
            end: t(7, 0),
            utc_offset_minutes: 0,
        };
        assert!(q.contains(at(23, 30)));
        assert!(q.contains(at(3, 0)));
        assert!(!q.contains(at(7, 0)));
        assert!(!q.contains(at(12, 0)));
    }

    #[test]
    fn offset_shifts_the_window_into_local_time() {
        // 22:00-07:00 in UTC-5: 04:00 UTC is 23:00 local (quiet), 13:00 UTC is 08:00 local (not).
        let q = QuietHours {
            start: t(22, 0),
            end: t(7, 0),
            utc_offset_minutes: -300,
        };
        assert!(q.contains(at(4, 0)));
        assert!(!q.contains(at(13, 0)));
    }

    #[test]
    fn empty_window_never_matches() {
        let q = QuietHours {
            start: t(8, 0),
            end: t(8, 0),
            utc_offset_minutes: 0,
        };
        assert!(!q.contains(at(8, 0)));
        assert!(!q.contains(at(20, 0)));
    }

    #[test]
    fn preferences_survive_json_and_tolerate_missing_fields() {
        let mut p = NotificationPreferences::default();
        p.kinds.insert(
            NotificationKind::AgentResumed,
            KindPreference {
                enabled: false,
                min_severity: Some(Severity::Warning),
                toast: false,
            },
        );
        p.quiet_hours = Some(QuietHours {
            start: t(22, 0),
            end: t(7, 0),
            utc_offset_minutes: 60,
        });
        let back: NotificationPreferences =
            serde_json::from_str(&serde_json::to_string(&p).unwrap()).unwrap();
        assert_eq!(back, p);

        let sparse: NotificationPreferences = serde_json::from_str("{}").unwrap();
        assert!(sparse.for_kind(NotificationKind::ApprovalNeeded).enabled);
        assert!(sparse.critical_breaks_quiet_hours);
        assert_eq!(sparse.dedupe_window_secs, 600);
    }

    #[test]
    fn effective_minimum_is_the_stricter_one() {
        let mut p = NotificationPreferences {
            min_severity: Severity::Success,
            ..Default::default()
        };
        p.kinds.insert(
            NotificationKind::TaskCompleted,
            KindPreference {
                enabled: true,
                min_severity: Some(Severity::Info),
                toast: true,
            },
        );
        p.kinds.insert(
            NotificationKind::AgentFailed,
            KindPreference {
                enabled: true,
                min_severity: Some(Severity::Critical),
                toast: true,
            },
        );
        assert_eq!(
            p.effective_min_severity(NotificationKind::TaskCompleted),
            Severity::Success
        );
        assert_eq!(
            p.effective_min_severity(NotificationKind::AgentFailed),
            Severity::Critical
        );
    }
}
