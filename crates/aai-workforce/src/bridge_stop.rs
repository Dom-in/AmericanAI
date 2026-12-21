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
use aai_bridge::hub::{BridgeHub, HaltReport, WhyUnconfirmed};
use aai_core::{Event, EventBus, EventKind};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tokio::sync::broadcast::error::RecvError;

/// Reason given to devices when the owner's emergency stop is engaged.
pub const EMERGENCY_STOP_REASON: &str = "the owner engaged the emergency stop";

const FIRST_RETRY: Duration = Duration::from_secs(2);
const LONGEST_RETRY: Duration = Duration::from_secs(60);

/// Put the hub in the state the flag says. Returns the halt report when
/// this engaged (or re-applied) the stop.
pub async fn sync_bridge_halt(
    hub: &BridgeHub,
    stopped: bool,
) -> Result<Option<HaltReport>, BridgeError> {
    if stopped {
        Ok(Some(hub.halt(EMERGENCY_STOP_REASON).await))
    } else {
        hub.resume().await.map(|()| None)
    }
}

/// What the owner should know about a stop that is not complete on every
/// device or not on record. `None` when there is nothing to tell.
fn owner_notice(report: &HaltReport) -> Option<String> {
    let mut said = Vec::new();
    if !report.unconfirmed.is_empty() {
        let devices: Vec<String> = report
            .unconfirmed
            .iter()
            .map(|d| {
                let why = match d.why {
                    WhyUnconfirmed::Offline => "not connected; it is stopped when it connects",
                    WhyUnconfirmed::NotReached => "could not be reached",
                    WhyUnconfirmed::NoAnswer => "was told to stop but did not answer",
                    WhyUnconfirmed::OldVersion => {
                        "was told to stop; its version cannot confirm, update AmericanAI there"
                    }
                };
                format!("{} ({why})", d.name)
            })
            .collect();
        said.push(format!(
            "These devices did not confirm the stop and may still be working: {}.",
            devices.join(", ")
        ));
    }
    if !report.not_recorded.is_empty() {
        said.push(
            "Part of the stop could not be saved. It holds; saving is tried again.".to_string(),
        );
    }
    (!said.is_empty()).then(|| said.join(" "))
}

/// Mirror the application's emergency stop onto the hub until the bus
/// closes. Applies the flag's current value first; after missed events it
/// re-reads the flag. The owner is told (`DeviceStopIncomplete`) when a
/// device did not confirm or part of the stop could not be recorded; the
/// latter is tried again until it is, or the stop is released.
pub fn follow_emergency_stop(
    hub: BridgeHub,
    bus: &EventBus,
    flag: Arc<AtomicBool>,
) -> tokio::task::JoinHandle<()> {
    // Subscribe before reading the flag, so no change falls in between.
    let mut events = bus.subscribe();
    let bus = bus.clone();
    tokio::spawn(async move {
        let mut wait = FIRST_RETRY;
        let mut told = None;
        let mut incomplete = false;
        let mut next = Some(flag.load(Ordering::SeqCst));
        loop {
            if let Some(stopped) = next.take() {
                match sync_bridge_halt(&hub, stopped).await {
                    Ok(Some(report)) => {
                        incomplete = !report.not_recorded.is_empty();
                        let notice = owner_notice(&report);
                        if let Some(text) = &notice
                            && told != notice
                        {
                            bus.publish(Event::new(
                                EventKind::DeviceStopIncomplete,
                                text.clone(),
                                serde_json::Value::Null,
                            ));
                        }
                        told = notice;
                    }
                    Ok(None) => (incomplete, told) = (false, None),
                    Err(e) => {
                        tracing::error!(stopped, error = %e, "could not apply the emergency stop to paired devices");
                    }
                }
            }
            if !incomplete {
                wait = FIRST_RETRY;
            }
            tokio::select! {
                event = events.recv() => match event {
                    Ok(event) => match event.kind {
                        EventKind::EmergencyStop => next = Some(true),
                        EventKind::EmergencyResume => next = Some(false),
                        _ => {}
                    },
                    Err(RecvError::Lagged(_)) => next = Some(flag.load(Ordering::SeqCst)),
                    Err(RecvError::Closed) => break,
                },
                () = tokio::time::sleep(wait), if incomplete => {
                    wait = (wait * 2).min(LONGEST_RETRY);
                    next = Some(flag.load(Ordering::SeqCst));
                }
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use aai_bridge::hub::UnconfirmedDevice;
    use aai_core::id::DeviceId;

    #[test]
    fn the_owner_is_told_which_devices_did_not_confirm_and_what_is_not_saved() {
        assert_eq!(owner_notice(&HaltReport::default()), None);
        let report = HaltReport {
            unconfirmed: vec![UnconfirmedDevice {
                device: DeviceId::new(),
                name: "laptop".into(),
                why: WhyUnconfirmed::NoAnswer,
            }],
            not_recorded: vec!["x".into()],
            ..HaltReport::default()
        };
        let text = owner_notice(&report).unwrap();
        assert!(text.contains("laptop (was told to stop but did not answer)"));
        assert!(text.contains("could not be saved"));
    }
}
