//! Outbound rate limit: a per-minute cap (Telegram's FAQ asks for no more
//! than about one message per second to one chat,
//! <https://core.telegram.org/bots/faq#my-bot-is-hitting-limits-how-do-i-avoid-this>)
//! plus the server's own `retry_after` (HTTP 429,
//! <https://core.telegram.org/bots/api#responseparameters>), which blocks
//! every request until it has passed.

use chrono::{DateTime, Duration, Utc};
use std::collections::VecDeque;

#[derive(Debug)]
pub struct Limiter {
    per_minute: usize,
    sent: VecDeque<DateTime<Utc>>,
    blocked_until: Option<DateTime<Utc>>,
}

impl Limiter {
    pub fn new(per_minute: usize) -> Self {
        Self {
            per_minute: per_minute.max(1),
            sent: VecDeque::new(),
            blocked_until: None,
        }
    }

    /// `Ok` when a request may go now, else how long to wait.
    pub fn check_send(&mut self, now: DateTime<Utc>) -> Result<(), Duration> {
        self.check_blocked(now)?;
        let window_start = now - Duration::seconds(60);
        while self.sent.front().is_some_and(|t| *t <= window_start) {
            self.sent.pop_front();
        }
        if self.sent.len() >= self.per_minute {
            let oldest = self.sent.front().copied().unwrap_or(now);
            return Err((oldest + Duration::seconds(60) - now).max(Duration::seconds(1)));
        }
        Ok(())
    }

    /// Only the server's `retry_after` (polls are not counted against the cap).
    pub fn check_blocked(&self, now: DateTime<Utc>) -> Result<(), Duration> {
        match self.blocked_until {
            Some(until) if until > now => Err(until - now),
            _ => Ok(()),
        }
    }

    pub fn record_send(&mut self, now: DateTime<Utc>) {
        self.sent.push_back(now);
    }

    /// Honour a 429. `retry_after` is clamped to [1 s, 1 h].
    pub fn block_for(&mut self, now: DateTime<Utc>, retry_after_secs: u64) {
        let secs = retry_after_secs.clamp(1, 3600) as i64;
        let until = now + Duration::seconds(secs);
        if self.blocked_until.is_none_or(|b| b < until) {
            self.blocked_until = Some(until);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn caps_per_minute_then_frees() {
        let t0 = Utc::now();
        let mut l = Limiter::new(2);
        for _ in 0..2 {
            assert!(l.check_send(t0).is_ok());
            l.record_send(t0);
        }
        assert!(l.check_send(t0).is_err());
        assert!(l.check_send(t0 + Duration::seconds(61)).is_ok());
    }

    #[test]
    fn retry_after_blocks() {
        let t0 = Utc::now();
        let mut l = Limiter::new(10);
        l.block_for(t0, 30);
        assert_eq!(l.check_send(t0), Err(Duration::seconds(30)));
        assert!(l.check_blocked(t0 + Duration::seconds(31)).is_ok());
    }
}
