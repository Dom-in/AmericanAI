//! AmericanAI composition root.
//!
//! [`AppCore`] wires the subsystems together. The desktop app, the Bridge
//! service and integration tests all construct one of these; none of them
//! reach into subsystems' internals.

use aai_core::{CoreError, CoreResult, Event, EventBus, EventKind};
use aai_gateway::{Gateway, KeyringStore, MemorySecretStore, SecretStore};
use aai_storage::Db;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

const SETTING_EMERGENCY_STOP: &str = "emergency_stop";

#[derive(Clone)]
pub struct AppCore {
    pub db: Db,
    pub bus: EventBus,
    pub gateway: Gateway,
    emergency_stop: Arc<AtomicBool>,
}

impl AppCore {
    /// Open the application against a data directory, using the OS credential store.
    pub async fn open(data_dir: &Path) -> CoreResult<Self> {
        let db = Db::open(&data_dir.join("americanai.db")).await?;
        Self::assemble(db, Arc::new(KeyringStore::new("AmericanAI"))).await
    }

    /// Fully in-memory instance for tests: no files, no OS credential store.
    pub async fn open_in_memory() -> CoreResult<Self> {
        let db = Db::open_in_memory().await?;
        Self::assemble(db, Arc::new(MemorySecretStore::default())).await
    }

    async fn assemble(db: Db, secrets: Arc<dyn SecretStore>) -> CoreResult<Self> {
        let bus = EventBus::default();
        let gateway = Gateway::new(&db, secrets, bus.clone());
        let stopped = db.settings().get::<bool>(SETTING_EMERGENCY_STOP).await?.unwrap_or(false);
        let core = Self { db, bus, gateway, emergency_stop: Arc::new(AtomicBool::new(stopped)) };
        core.spawn_event_persister();
        Ok(core)
    }

    /// Single writer of the durable event log: everything published on the bus is persisted.
    fn spawn_event_persister(&self) {
        let mut rx = self.bus.subscribe();
        let log = self.db.events();
        tokio::spawn(async move {
            loop {
                match rx.recv().await {
                    Ok(ev) => {
                        if let Err(e) = log.append(&ev).await {
                            tracing::error!(error = %e, "failed to persist event");
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(n)) => {
                        tracing::error!(missed = n, "event persister lagged; events were not recorded");
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                }
            }
        });
    }

    pub fn is_stopped(&self) -> bool {
        self.emergency_stop.load(Ordering::SeqCst)
    }

    /// Engage or release the global emergency stop. Persisted, so it survives restarts.
    pub async fn set_emergency_stop(&self, stop: bool) -> CoreResult<()> {
        self.db.settings().set(SETTING_EMERGENCY_STOP, &stop).await?;
        self.emergency_stop.store(stop, Ordering::SeqCst);
        let (kind, msg) = if stop { (EventKind::EmergencyStop, "Emergency stop engaged: all agent activity halted") } else { (EventKind::EmergencyResume, "Emergency stop released") };
        self.bus.publish(Event::new(kind, msg, serde_json::Value::Null));
        Ok(())
    }

    /// Guard for anything that would start model or tool activity.
    pub fn ensure_running(&self) -> CoreResult<()> {
        if self.is_stopped() {
            return Err(CoreError::PermissionDenied("emergency stop is engaged".into()));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn emergency_stop_persists_and_is_logged() {
        let core = AppCore::open_in_memory().await.unwrap();
        assert!(core.ensure_running().is_ok());
        core.set_emergency_stop(true).await.unwrap();
        assert!(core.ensure_running().is_err());
        assert_eq!(core.db.settings().get::<bool>("emergency_stop").await.unwrap(), Some(true));
        // The persister runs on a background task.
        for _ in 0..50 {
            if !core.db.events().recent(5).await.unwrap().is_empty() { return; }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        panic!("emergency stop event was not persisted");
    }
}
