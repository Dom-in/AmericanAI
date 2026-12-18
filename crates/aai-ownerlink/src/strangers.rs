//! Limits on what unpaired senders can cost us (N20).
//!
//! A bot's username is public, so anyone can message it. Without limits a
//! stranger could grow the event log and the audit trail without bound, and
//! a few 8-letter messages could burn the owner's pairing code.
//!
//! * **Per-sender rate.** Each sender (by salted hash) gets a few messages a
//!   minute. Past that, one "rate limited" event is logged and the rest of
//!   the minute is dropped without being looked at.
//! * **Global log cap.** At most a fixed number of stranger events are logged
//!   per minute across all senders; past that one "flood" event is logged
//!   and the rest only counted. The count is reported with the next event.
//!   The cap only limits logging: a real pairing code is still redeemed.
//! * **Pairing budget.** Each sender gets a small number of wrong codes per
//!   pairing; guesses past it are not checked and do not count against the
//!   code. The code is burnt only after the global number of wrong codes.
//!
//! All state is in memory and bounded; it resets when the app restarts.

use chrono::{DateTime, Duration, Utc};
use std::collections::HashMap;

/// How many senders are tracked at once. Past this (after dropping expired
/// windows) new senders are dropped until the window passes.
const MAX_TRACKED_SENDERS: usize = 4096;

/// What to do with a message from an unpaired sender.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SenderRate {
    /// Within the sender's rate: handle it.
    Ok,
    /// The sender just went over: log that once, do not handle the message.
    JustLimited,
    /// Over the rate (or too many senders): drop silently.
    Limited,
}

/// Whether a stranger event may be written to the log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LogSlot {
    /// Log it. `dropped` events were not logged since the last logged one.
    Ok { dropped: u64 },
    /// The cap was just reached: log one flood event instead.
    JustCapped,
    /// Over the cap: count it only.
    Capped,
}

/// Whether a sender's pairing guess may be checked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Guess {
    Allowed,
    /// The sender has used up its wrong codes for this pairing.
    OverBudget,
}

#[derive(Debug, Clone, Copy)]
struct Window {
    start: DateTime<Utc>,
    count: u32,
}

#[derive(Debug)]
pub struct StrangerGuard {
    per_sender: u32,
    global: u32,
    guess_budget: u32,
    senders: HashMap<String, Window>,
    log_window: Option<Window>,
    dropped: u64,
    guesses: HashMap<String, u32>,
    last_prune: Option<DateTime<Utc>>,
    /// When the current code was burnt by wrong guesses, for the desk.
    pub burnt_at: Option<DateTime<Utc>>,
}

fn window() -> Duration {
    Duration::seconds(60)
}

impl StrangerGuard {
    pub fn new(per_sender_per_minute: u32, logged_per_minute: u32, guess_budget: u32) -> Self {
        Self {
            per_sender: per_sender_per_minute.max(1),
            global: logged_per_minute.max(1),
            guess_budget: guess_budget.max(1),
            senders: HashMap::new(),
            log_window: None,
            dropped: 0,
            guesses: HashMap::new(),
            last_prune: None,
            burnt_at: None,
        }
    }

    /// Count a message from an unpaired sender.
    pub fn sender(&mut self, sender: &str, now: DateTime<Utc>) -> SenderRate {
        if !self.senders.contains_key(sender) && self.senders.len() >= MAX_TRACKED_SENDERS {
            self.senders.retain(|_, w| now - w.start < window());
            if self.senders.len() >= MAX_TRACKED_SENDERS {
                return SenderRate::Limited;
            }
        }
        let w = self.senders.entry(sender.to_string()).or_insert(Window {
            start: now,
            count: 0,
        });
        if now - w.start >= window() {
            *w = Window {
                start: now,
                count: 0,
            };
        }
        w.count = w.count.saturating_add(1);
        match w.count {
            c if c <= self.per_sender => SenderRate::Ok,
            c if c == self.per_sender + 1 => SenderRate::JustLimited,
            _ => SenderRate::Limited,
        }
    }

    /// Ask for a slot in the stranger log.
    pub fn log_slot(&mut self, now: DateTime<Utc>) -> LogSlot {
        let w = match &mut self.log_window {
            Some(w) if now - w.start < window() => w,
            slot => slot.insert(Window {
                start: now,
                count: 0,
            }),
        };
        w.count = w.count.saturating_add(1);
        if w.count <= self.global {
            LogSlot::Ok {
                dropped: std::mem::take(&mut self.dropped),
            }
        } else if w.count == self.global + 1 {
            LogSlot::JustCapped
        } else {
            self.dropped = self.dropped.saturating_add(1);
            LogSlot::Capped
        }
    }

    /// May this sender's pairing guess be checked?
    pub fn guess(&self, sender: &str) -> Guess {
        if self.guesses.get(sender).copied().unwrap_or(0) >= self.guess_budget {
            Guess::OverBudget
        } else {
            Guess::Allowed
        }
    }

    /// Count a wrong code from this sender.
    pub fn wrong_guess(&mut self, sender: &str) {
        let n = self.guesses.entry(sender.to_string()).or_insert(0);
        *n = n.saturating_add(1);
    }

    /// The code was burnt: remember when, for the desk.
    pub fn burnt(&mut self, now: DateTime<Utc>) {
        self.guesses.clear();
        self.burnt_at = Some(now);
    }

    /// A new pairing code (or none, or a completed pairing): every sender's
    /// budget starts again and any burnt notice is cleared.
    pub fn new_pairing(&mut self) {
        self.guesses.clear();
        self.burnt_at = None;
    }

    /// True at most once an hour: time to drop old stranger events.
    pub fn prune_due(&mut self, now: DateTime<Utc>) -> bool {
        if self
            .last_prune
            .is_some_and(|t| now - t < Duration::hours(1))
        {
            return false;
        }
        self.last_prune = Some(now);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t0() -> DateTime<Utc> {
        DateTime::parse_from_rfc3339("2026-12-18T09:00:00Z")
            .unwrap()
            .with_timezone(&Utc)
    }

    #[test]
    fn per_sender_rate_limits_then_frees() {
        let mut g = StrangerGuard::new(2, 100, 3);
        assert_eq!(g.sender("a", t0()), SenderRate::Ok);
        assert_eq!(g.sender("a", t0()), SenderRate::Ok);
        assert_eq!(g.sender("a", t0()), SenderRate::JustLimited);
        assert_eq!(g.sender("a", t0()), SenderRate::Limited);
        // Another sender is not affected.
        assert_eq!(g.sender("b", t0()), SenderRate::Ok);
        assert_eq!(g.sender("a", t0() + window()), SenderRate::Ok);
    }

    #[test]
    fn global_cap_logs_one_flood_event_and_reports_the_dropped_count() {
        let mut g = StrangerGuard::new(5, 2, 3);
        assert_eq!(g.log_slot(t0()), LogSlot::Ok { dropped: 0 });
        assert_eq!(g.log_slot(t0()), LogSlot::Ok { dropped: 0 });
        assert_eq!(g.log_slot(t0()), LogSlot::JustCapped);
        assert_eq!(g.log_slot(t0()), LogSlot::Capped);
        assert_eq!(g.log_slot(t0()), LogSlot::Capped);
        let later = t0() + window();
        assert_eq!(g.log_slot(later), LogSlot::Ok { dropped: 2 });
        assert_eq!(g.log_slot(later), LogSlot::Ok { dropped: 0 });
    }

    #[test]
    fn guess_budget_is_per_sender_and_resets_with_a_new_code() {
        let mut g = StrangerGuard::new(5, 5, 2);
        g.wrong_guess("a");
        assert_eq!(g.guess("a"), Guess::Allowed);
        g.wrong_guess("a");
        assert_eq!(g.guess("a"), Guess::OverBudget);
        assert_eq!(g.guess("b"), Guess::Allowed);
        g.burnt(t0());
        assert_eq!(g.guess("a"), Guess::Allowed);
        assert_eq!(g.burnt_at, Some(t0()));
        g.new_pairing();
        assert_eq!(g.burnt_at, None);
    }

    #[test]
    fn pruning_is_due_hourly() {
        let mut g = StrangerGuard::new(5, 5, 2);
        assert!(g.prune_due(t0()));
        assert!(!g.prune_due(t0() + Duration::minutes(59)));
        assert!(g.prune_due(t0() + Duration::minutes(60)));
    }

    #[test]
    fn tracked_senders_are_bounded() {
        let mut g = StrangerGuard::new(5, 5, 2);
        for i in 0..MAX_TRACKED_SENDERS {
            assert_eq!(g.sender(&i.to_string(), t0()), SenderRate::Ok);
        }
        assert_eq!(g.sender("new", t0()), SenderRate::Limited);
        assert_eq!(g.senders.len(), MAX_TRACKED_SENDERS);
        // Once the window has passed, old entries are dropped to make room.
        assert_eq!(g.sender("new", t0() + window()), SenderRate::Ok);
        assert_eq!(g.senders.len(), 1);
    }
}
