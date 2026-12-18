//! Manual check against the real Discord app on this computer:
//!
//! ```text
//! cargo run -p aai-presence --example live -- [seconds]
//! ```
//!
//! Shows a sample presence (basic, then detailed, then locked) and clears it
//! on exit. Prints the connection status as it changes.

use aai_presence::{
    DetailLevel, Focus, IpcConnector, PresenceSettings, PresenceState, ServiceConfig,
    build_activity, spawn,
};
use std::time::Duration;

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let secs: u64 = std::env::args()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .unwrap_or(50);
    let started = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let state = PresenceState {
        company: Some("Acme Robotics".into()),
        working_employees: 3,
        focus: Some(Focus::FixingCi),
        repository: Some("Vonsek/AmericasM".into()),
        session_started: Some(started),
        ..PresenceState::default()
    };
    let basic = PresenceSettings::default();
    println!(
        "sending: {}",
        serde_json::to_string_pretty(&build_activity(&state, &basic)).unwrap()
    );
    let h = spawn(IpcConnector, ServiceConfig::default(), basic, state);

    let mut status = h.subscribe_status();
    tokio::spawn(async move {
        loop {
            println!("status: {:?}", *status.borrow_and_update());
            if status.changed().await.is_err() {
                break;
            }
        }
    });

    let third = Duration::from_secs(secs / 3);
    tokio::time::sleep(third).await;
    println!("switching to detailed");
    h.set_settings(PresenceSettings {
        detail: DetailLevel::Detailed,
        ..PresenceSettings::default()
    });
    tokio::time::sleep(third).await;
    println!("locking");
    h.update_state(|s| s.locked = true);
    tokio::time::sleep(third).await;
    println!("shutting down (clears the presence)");
    h.shutdown().await;
}
