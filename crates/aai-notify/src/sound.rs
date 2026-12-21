//! When a toast makes a sound.
//!
//! [`crate::format`] marks the toasts worth one: something waits for the
//! owner, or something failed. Finished work and other good news stay
//! silent. [`SoundGate`] then takes the owner's switch, quiet hours and the
//! last sound into account.

use crate::format::Toast;
use crate::kind::{KindClass, NotifyKind};
use crate::prefs::{Moment, NotifyPrefs};
use chrono::{DateTime, Duration, Utc};

/// Toasts closer together than this make one sound.
pub const SOUND_GAP_SECS: i64 = 5;

/// Whether news of this kind is worth a sound at all.
pub fn worth_a_sound(kind: NotifyKind) -> bool {
    match kind.class() {
        KindClass::WaitingOnYou | KindClass::Problem | KindClass::Critical => true,
        KindClass::Info | KindClass::Chatty => false,
    }
}

/// Decides the sound of each toast as it goes out.
#[derive(Debug, Clone, Default)]
pub struct SoundGate {
    last: Option<DateTime<Utc>>,
}

impl SoundGate {
    /// Whether `toast`, shown at `now`, makes a sound. Quiet hours silence
    /// everything, also what the owner lets through them.
    pub fn admit(&mut self, toast: &Toast, prefs: &NotifyPrefs, now: Moment) -> bool {
        if !toast.sound || !prefs.sound || prefs.is_quiet(now.local) {
            return false;
        }
        let gap = Duration::seconds(SOUND_GAP_SECS);
        // A clock set back must not keep it silent, so only a past sound counts.
        if self
            .last
            .is_some_and(|last| last <= now.utc && now.utc - last < gap)
        {
            return false;
        }
        self.last = Some(now.utc);
        true
    }

    /// The next toast may sound whatever went before it.
    pub fn reset(&mut self) {
        self.last = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::format::{self, Candidate};
    use crate::prefs::QuietHours;
    use chrono::{NaiveDate, NaiveTime};

    fn at(hour: u32, sec: u32) -> Moment {
        let local = NaiveDate::from_ymd_opt(2026, 12, 21)
            .unwrap()
            .and_hms_opt(hour, 0, sec)
            .unwrap();
        Moment {
            utc: local.and_utc(),
            local,
        }
    }

    fn toast(kind: NotifyKind) -> Toast {
        format::single(&Candidate::new(kind, "x", "X"))
    }

    #[test]
    fn needs_you_and_failures_sound_and_good_news_does_not() {
        for (kind, sounds) in [
            (NotifyKind::ToolApproval, true),
            (NotifyKind::Question, true),
            (NotifyKind::RunFailed, true),
            (NotifyKind::EmergencyStop, true),
            (NotifyKind::TaskCompleted, false),
            (NotifyKind::MilestoneReached, false),
        ] {
            let mut gate = SoundGate::default();
            assert_eq!(
                gate.admit(&toast(kind), &NotifyPrefs::default(), at(12, 0)),
                sounds,
                "{kind:?}"
            );
        }
        let good = format::digest(&[(NotifyKind::TaskCompleted, 3)]);
        assert!(!good.sound);
        let mixed = format::digest(&[(NotifyKind::TaskCompleted, 3), (NotifyKind::RunFailed, 1)]);
        assert!(mixed.sound);
        assert!(format::summary(&[(NotifyKind::ToolApproval, 2)]).sound);
    }

    #[test]
    fn the_switch_and_quiet_hours_silence_it() {
        let ask = toast(NotifyKind::ToolApproval);
        let off = NotifyPrefs {
            sound: false,
            ..Default::default()
        };
        assert!(!SoundGate::default().admit(&ask, &off, at(12, 0)));
        let time = |h| NaiveTime::from_hms_opt(h, 0, 0).unwrap();
        let quiet = NotifyPrefs {
            quiet_hours: Some(QuietHours {
                start: time(22),
                end: time(7),
            }),
            // Shown during quiet hours, but without a sound.
            approvals_bypass_quiet_hours: true,
            critical_bypasses_quiet_hours: true,
            ..Default::default()
        };
        for t in [&ask, &toast(NotifyKind::EmergencyStop)] {
            assert!(!SoundGate::default().admit(t, &quiet, at(23, 0)));
        }
        assert!(SoundGate::default().admit(&ask, &quiet, at(12, 0)));
    }

    #[test]
    fn several_at_once_make_one_sound() {
        let prefs = NotifyPrefs::default();
        let ask = toast(NotifyKind::ToolApproval);
        let mut gate = SoundGate::default();
        // A silent toast does not use the sound up.
        assert!(!gate.admit(&toast(NotifyKind::TaskCompleted), &prefs, at(12, 0)));
        assert!(gate.admit(&ask, &prefs, at(12, 0)));
        assert!(!gate.admit(&ask, &prefs, at(12, 0)));
        assert!(!gate.admit(&ask, &prefs, at(12, 4)));
        assert!(gate.admit(&ask, &prefs, at(12, 5)));
        // The clock went back an hour.
        assert!(gate.admit(&ask, &prefs, at(11, 0)));
        gate.reset();
        assert!(gate.admit(&ask, &prefs, at(11, 0)));
    }
}
