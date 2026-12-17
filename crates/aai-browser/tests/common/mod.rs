//! Shared helpers for integration tests. Everything runs on loopback.
#![allow(dead_code)]

use aai_browser::{BrowserConfig, BrowserService, NetworkPolicy, RequestContext, Resolver, Scope};
use aai_core::EventBus;
use aai_storage::Db;
use async_trait::async_trait;
use axum::Router;
use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

/// Loopback allowed on any port, no politeness delay, short timeout.
pub fn test_config() -> BrowserConfig {
    let mut c = BrowserConfig {
        network: NetworkPolicy::loopback_for_tests(),
        ..BrowserConfig::default()
    };
    c.rate.min_interval_per_host = Duration::ZERO;
    c.limits.total_timeout = Duration::from_secs(5);
    c
}

pub async fn service(cfg: BrowserConfig) -> BrowserService {
    let db = Db::open_in_memory().await.unwrap();
    BrowserService::new(db, EventBus::new(16), cfg).unwrap()
}

/// Serve `app` on an ephemeral loopback port; returns `http://127.0.0.1:<port>`.
pub async fn serve(app: Router) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    format!("http://{addr}")
}

pub fn ctx() -> RequestContext {
    RequestContext::new("employee:e1", Scope::employee("c1", "e1"))
}

/// A resolver with fixed answers that counts lookups. Unknown names fail.
#[derive(Default)]
pub struct MapResolver {
    pub map: HashMap<String, Vec<IpAddr>>,
    pub calls: AtomicUsize,
}

impl MapResolver {
    pub fn new(entries: &[(&str, &str)]) -> Arc<Self> {
        let mut map: HashMap<String, Vec<IpAddr>> = HashMap::new();
        for (host, ip) in entries {
            map.entry((*host).to_string())
                .or_default()
                .push(ip.parse().unwrap());
        }
        Arc::new(Self {
            map,
            calls: AtomicUsize::new(0),
        })
    }

    pub fn calls(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }
}

#[async_trait]
impl Resolver for MapResolver {
    async fn resolve(&self, host: &str, _port: u16) -> std::io::Result<Vec<IpAddr>> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.map
            .get(host)
            .cloned()
            .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, "no such host"))
    }
}
