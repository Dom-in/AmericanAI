//! Per-host politeness: minimum spacing between requests and concurrency caps.

use crate::BrowserError;
use crate::types::RateConfig;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio::time::Instant;

struct HostState {
    permits: Arc<Semaphore>,
    next_slot: Instant,
}

pub struct HostLimiter {
    cfg: RateConfig,
    global: Arc<Semaphore>,
    hosts: Mutex<HashMap<String, HostState>>,
}

/// Held for the duration of one request.
#[derive(Debug)]
pub struct HostPermit {
    _global: OwnedSemaphorePermit,
    _host: OwnedSemaphorePermit,
    /// How long the caller was delayed by the spacing rule.
    pub waited: Duration,
}

impl HostLimiter {
    pub fn new(cfg: RateConfig) -> Self {
        let global = Arc::new(Semaphore::new(cfg.max_concurrent_total.max(1)));
        Self {
            cfg,
            global,
            hosts: Mutex::new(HashMap::new()),
        }
    }

    /// Wait for a slot for `host`. The caller's overall timeout bounds the wait.
    pub async fn acquire(&self, host: &str) -> Result<HostPermit, BrowserError> {
        let host_sem = {
            let mut map = self.hosts.lock().unwrap_or_else(|p| p.into_inner());
            self.prune(&mut map);
            map.entry(host.to_string())
                .or_insert_with(|| HostState {
                    permits: Arc::new(Semaphore::new(self.cfg.max_concurrent_per_host.max(1))),
                    next_slot: Instant::now(),
                })
                .permits
                .clone()
        };
        // Neither semaphore is ever closed; if that invariant breaks, fail the request.
        let closed = |_| BrowserError::Network("rate limiter is shut down".into());
        let host_permit = host_sem.acquire_owned().await.map_err(closed)?;
        let global_permit = self.global.clone().acquire_owned().await.map_err(closed)?;
        let start = Instant::now();
        let slot = {
            let mut map = self.hosts.lock().unwrap_or_else(|p| p.into_inner());
            let now = Instant::now();
            match map.get_mut(host) {
                Some(state) => {
                    let slot = state.next_slot.max(now);
                    state.next_slot = slot + self.cfg.min_interval_per_host;
                    slot
                }
                // Pruned between the two locks: no history, go now.
                None => now,
            }
        };
        tokio::time::sleep_until(slot).await;
        Ok(HostPermit {
            _global: global_permit,
            _host: host_permit,
            waited: start.elapsed(),
        })
    }

    fn prune(&self, map: &mut HashMap<String, HostState>) {
        if map.len() < 2048 {
            return;
        }
        let now = Instant::now();
        let cap = self.cfg.max_concurrent_per_host.max(1);
        map.retain(|_, s| {
            s.next_slot > now
                || s.permits.available_permits() < cap
                || Arc::strong_count(&s.permits) > 1
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg(ms: u64, per_host: usize, total: usize) -> RateConfig {
        RateConfig {
            min_interval_per_host: Duration::from_millis(ms),
            max_concurrent_per_host: per_host,
            max_concurrent_total: total,
        }
    }

    #[tokio::test]
    async fn requests_to_one_host_are_spaced() {
        let l = HostLimiter::new(cfg(80, 4, 4));
        let t = std::time::Instant::now();
        let a = l.acquire("a.example").await.unwrap();
        drop(a);
        let b = l.acquire("a.example").await.unwrap();
        drop(b);
        let c = l.acquire("a.example").await.unwrap();
        assert!(
            t.elapsed() >= Duration::from_millis(160),
            "third request must wait two intervals, waited {:?}",
            t.elapsed()
        );
        assert!(c.waited >= Duration::from_millis(40));
    }

    #[tokio::test]
    async fn different_hosts_do_not_delay_each_other() {
        let l = HostLimiter::new(cfg(500, 4, 4));
        let t = std::time::Instant::now();
        let _a = l.acquire("a.example").await.unwrap();
        let _b = l.acquire("b.example").await.unwrap();
        assert!(t.elapsed() < Duration::from_millis(300));
    }

    #[tokio::test]
    async fn per_host_concurrency_is_capped() {
        let l = Arc::new(HostLimiter::new(cfg(0, 1, 4)));
        let first = l.acquire("a.example").await.unwrap();
        let l2 = l.clone();
        let waiter = tokio::spawn(async move { l2.acquire("a.example").await });
        tokio::time::sleep(Duration::from_millis(80)).await;
        assert!(
            !waiter.is_finished(),
            "second request must wait for the first to finish"
        );
        drop(first);
        let second = tokio::time::timeout(Duration::from_secs(2), waiter)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        drop(second);
    }

    #[tokio::test]
    async fn total_concurrency_is_capped_across_hosts() {
        let l = Arc::new(HostLimiter::new(cfg(0, 4, 1)));
        let first = l.acquire("a.example").await.unwrap();
        let l2 = l.clone();
        let waiter = tokio::spawn(async move { l2.acquire("b.example").await });
        tokio::time::sleep(Duration::from_millis(80)).await;
        assert!(!waiter.is_finished());
        drop(first);
        tokio::time::timeout(Duration::from_secs(2), waiter)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
    }
}
