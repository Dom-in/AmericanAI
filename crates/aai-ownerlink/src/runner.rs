//! The background loop: flush the outbox, then long-poll `getUpdates`.
//!
//! * Idle (no network at all) while the channel is off, paused, in error, or
//!   neither paired nor pairing. A desk command or a new notice wakes it.
//! * Long polling only; no webhook, because a desktop app has no public
//!   endpoint (<https://core.telegram.org/bots/api#getupdates>).
//! * Errors back off exponentially (1 s to 60 s); a 429 waits `retry_after`;
//!   an empty poll that returns early is followed by a pause, so the loop
//!   never spins.

use crate::error::{ChannelError, LinkError};
use crate::link::OwnerLink;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::watch;
use tokio::task::JoinHandle;

const IDLE_RECHECK: Duration = Duration::from_secs(30);
const MIN_ROUND: Duration = Duration::from_secs(1);
const MAX_BACKOFF: Duration = Duration::from_secs(60);
/// Longest wait before messages are read again when only our own database
/// is the problem: "/stop" must get through all the same.
const MAX_STORAGE_WAIT: Duration = Duration::from_secs(5);

pub struct RunnerHandle {
    stop: watch::Sender<bool>,
    join: JoinHandle<()>,
}

impl RunnerHandle {
    /// Stop the loop and wait for it.
    pub async fn shutdown(self) {
        let _ = self.stop.send(true);
        let _ = self.join.await;
    }
}

#[derive(Debug, Default)]
pub(crate) struct Backoff {
    failures: u32,
}

impl Backoff {
    pub(crate) fn reset(&mut self) {
        self.failures = 0;
    }
    pub(crate) fn after(&mut self, e: &LinkError) -> Duration {
        if let LinkError::Channel(ChannelError::RateLimited(secs)) = e {
            return Duration::from_secs((*secs).clamp(1, 3600));
        }
        self.pause()
    }
    /// One more failure in a row.
    pub(crate) fn pause(&mut self) -> Duration {
        self.failures = self.failures.saturating_add(1);
        let secs = 1u64 << self.failures.min(7).saturating_sub(1);
        Duration::from_secs(secs).min(MAX_BACKOFF)
    }
}

/// Start the loop. Call once per channel at app start; it does nothing
/// until the owner enables and pairs the channel.
pub fn spawn(link: Arc<OwnerLink>) -> RunnerHandle {
    let (stop, mut stopped) = watch::channel(false);
    let join = tokio::spawn(async move {
        let mut backoff = Backoff::default();
        // Sending has its own pace: a queue that cannot be written must not
        // keep messages from being read, nor send the same one at every turn.
        let mut sending = Backoff::default();
        let mut send_again_at = Instant::now();
        loop {
            if *stopped.borrow() {
                break;
            }
            let active = match link.should_run().await {
                Ok(a) => a,
                Err(e) => {
                    tracing::warn!(error = %e, "owner link state unreadable");
                    false
                }
            };
            if !active {
                tokio::select! {
                    _ = link.woken() => {}
                    _ = tokio::time::sleep(IDLE_RECHECK) => {}
                    _ = stopped.changed() => break,
                }
                continue;
            }
            let mut delay = None;
            if Instant::now() >= send_again_at {
                match link.flush_outbox().await {
                    Ok(_) => sending.reset(),
                    Err(e @ LinkError::Storage(_)) => {
                        tracing::warn!(error = %e, "owner link queue not readable or writable");
                        send_again_at = Instant::now() + sending.after(&e);
                    }
                    Err(e) => {
                        tracing::warn!(error = %e, "owner link send failed");
                        delay = Some(backoff.after(&e));
                    }
                }
            }
            if delay.is_none() {
                let started = Instant::now();
                tokio::select! {
                    r = link.poll_once() => match r {
                        Ok(n) => {
                            backoff.reset();
                            if n == 0 && started.elapsed() < MIN_ROUND {
                                delay = Some(MIN_ROUND);
                            }
                        }
                        Err(e) => {
                            tracing::warn!(error = %e, "owner link poll failed");
                            let wait = backoff.after(&e);
                            delay = Some(match e {
                                LinkError::Storage(_) => wait.min(MAX_STORAGE_WAIT),
                                _ => wait,
                            });
                        }
                    },
                    // New outbound work: abandon this poll (updates are only
                    // confirmed by the next offset, so none are lost).
                    _ = link.woken() => {}
                    _ = stopped.changed() => break,
                }
            }
            if let Some(d) = delay {
                tokio::select! {
                    _ = tokio::time::sleep(d) => {}
                    _ = stopped.changed() => break,
                }
            }
        }
    });
    RunnerHandle { stop, join }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backoff_grows_and_caps_and_honours_retry_after() {
        let mut b = Backoff::default();
        let t = LinkError::Channel(ChannelError::Transient("x".into()));
        let seq: Vec<u64> = (0..8).map(|_| b.after(&t).as_secs()).collect();
        assert_eq!(seq, vec![1, 2, 4, 8, 16, 32, 60, 60]);
        assert_eq!(
            b.after(&LinkError::Channel(ChannelError::RateLimited(7)))
                .as_secs(),
            7
        );
    }
}
