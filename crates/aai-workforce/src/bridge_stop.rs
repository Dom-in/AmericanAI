//! The owner's emergency stop reaches paired devices.
//!
//! The application keeps one emergency-stop flag and announces changes on
//! the event bus (`EmergencyStop` / `EmergencyResume`). [`follow_emergency_stop`]
//! mirrors that onto the Bridge hub: engaging the stop calls
//! [`BridgeHub::halt`] (every lease taken back, every connected device told to
//! stop, remote inference cancelled, nothing dispatched); releasing it calls
//! [`BridgeHub::resume`]. [`sync_bridge_halt`] does the same once, from the
//! flag, for startup (the hub's halt is not persisted; the application's
//! flag is).

use aai_bridge::BridgeError;
use aai_bridge::hub::{BridgeHub, HaltReport};
use aai_core::{EventBus, EventKind};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use tokio::sync::broadcast::error::RecvError;

/// Reason given to devices when the owner's emergency stop is engaged.
pub const EMERGENCY_STOP_REASON: &str = "the owner engaged the emergency stop";

/// Put the hub in the state the flag says. Returns the halt report when
/// this engaged (or re-applied) the stop.
pub async fn sync_bridge_halt(
    hub: &BridgeHub,
    stopped: bool,
) -> Result<Option<HaltReport>, BridgeError> {
    if stopped {
        hub.halt(EMERGENCY_STOP_REASON).await.map(Some)
    } else {
        hub.resume().await.map(|()| None)
    }
}

/// Mirror the application's emergency stop onto the hub until the bus
/// closes. Applies the flag's current value first; after missed events it
/// re-reads the flag.
pub fn follow_emergency_stop(
    hub: BridgeHub,
    bus: &EventBus,
    flag: Arc<AtomicBool>,
) -> tokio::task::JoinHandle<()> {
    // Subscribe before reading the flag, so no change falls in between.
    let mut events = bus.subscribe();
    tokio::spawn(async move {
        let apply = |stopped: bool| {
            let hub = hub.clone();
            async move {
                if let Err(e) = sync_bridge_halt(&hub, stopped).await {
                    tracing::error!(stopped, error = %e, "could not apply the emergency stop to paired devices");
                }
            }
        };
        apply(flag.load(Ordering::SeqCst)).await;
        loop {
            match events.recv().await {
                Ok(event) => match event.kind {
                    EventKind::EmergencyStop => apply(true).await,
                    EventKind::EmergencyResume => apply(false).await,
                    _ => {}
                },
                Err(RecvError::Lagged(_)) => apply(flag.load(Ordering::SeqCst)).await,
                Err(RecvError::Closed) => break,
            }
        }
    })
}
