//! The service against an in-memory fake Discord, on paused (virtual) time.

mod support;

use aai_presence::protocol::Opcode;
use aai_presence::{
    Activity, DetailLevel, Focus, PresenceHandle, PresenceSettings, PresenceState, PresenceStatus,
    ServiceConfig, build_activity, spawn,
};
use serde_json::json;
use std::time::Duration;
use support::FakeDiscord;
use tokio::time::{Instant, sleep};

fn config() -> ServiceConfig {
    ServiceConfig {
        pid: 4242,
        ..ServiceConfig::default()
    }
}

fn working(n: u32) -> PresenceState {
    PresenceState {
        locked: false,
        stopped: false,
        company: Some("Acme Robotics".into()),
        working_employees: n,
        focus: Some(Focus::FixingCi),
        repository: Some("Vonsek/AmericasM".into()),
        session_started: Some(1_766_000_000),
    }
}

fn detailed() -> PresenceSettings {
    PresenceSettings {
        detail: DetailLevel::Detailed,
        ..PresenceSettings::default()
    }
}

async fn wait_status(h: &PresenceHandle, want: PresenceStatus) {
    let mut rx = h.subscribe_status();
    tokio::time::timeout(Duration::from_secs(600), rx.wait_for(|s| *s == want))
        .await
        .unwrap_or_else(|_| panic!("status never became {want:?}; it is {:?}", h.status()))
        .unwrap();
}

fn activity_of(args: &serde_json::Value) -> Activity {
    serde_json::from_value(args["activity"].clone()).unwrap()
}

#[tokio::test(start_paused = true)]
async fn connects_handshakes_shows_the_presence_and_clears_on_shutdown() {
    let discord = FakeDiscord::new(true);
    let h = spawn(
        discord.connector.clone(),
        config(),
        PresenceSettings::default(),
        working(3),
    );
    let (mut peer, hello) = discord.accept_ready().await;
    assert_eq!(hello, json!({"v": 1, "client_id": "1577250438200434739"}));

    let args = peer.read_set_activity().await;
    assert_eq!(args["pid"], 4242);
    assert_eq!(
        Some(activity_of(&args)),
        build_activity(&working(3), &PresenceSettings::default())
    );
    assert_eq!(
        args["activity"]["buttons"],
        json!([{"label": "Try AmericanAI", "url": "https://github.com/Dom-in/AmericanAI"}])
    );
    assert_eq!(args["activity"]["assets"]["large_image"], "americanai_logo");
    wait_status(&h, PresenceStatus::Connected).await;

    h.shutdown().await;
    let (op, clear) = peer.read().await;
    assert_eq!(op, Opcode::Frame as u32);
    assert_eq!(clear["cmd"], "SET_ACTIVITY");
    assert_eq!(
        clear["args"],
        json!({"pid": 4242}),
        "a clear has no activity"
    );
    let (op, _) = peer.read().await;
    assert_eq!(op, Opcode::Close as u32);
    assert_eq!(h.status(), PresenceStatus::Off);
}

#[tokio::test(start_paused = true)]
async fn updates_are_throttled_and_coalesced_latest_wins() {
    let discord = FakeDiscord::new(true);
    let h = spawn(
        discord.connector.clone(),
        config(),
        PresenceSettings::default(),
        working(1),
    );
    let (mut peer, _) = discord.accept_ready().await;
    peer.read_set_activity().await;
    let first = Instant::now();

    h.set_state(working(2));
    h.set_state(working(3));
    h.set_state(working(4));
    assert!(
        peer.try_read(Duration::from_secs(14)).await.is_none(),
        "nothing may be sent within 15 s of the last update"
    );
    let args = peer.read_set_activity().await;
    assert!(first.elapsed() >= Duration::from_secs(15));
    assert_eq!(args["activity"]["state"], "4 employees working");
    assert!(
        peer.try_read(Duration::from_secs(60)).await.is_none(),
        "the intermediate states were coalesced"
    );

    // An unchanged state sends nothing at all.
    h.set_state(working(4));
    assert!(peer.try_read(Duration::from_secs(60)).await.is_none());
    h.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn locking_is_sent_at_once_and_hides_the_work() {
    let discord = FakeDiscord::new(true);
    let h = spawn(discord.connector.clone(), config(), detailed(), working(3));
    let (mut peer, _) = discord.accept_ready().await;
    let shown = peer.read_set_activity().await.to_string();
    assert!(shown.contains("Acme Robotics") && shown.contains("AmericasM"));

    let before = Instant::now();
    h.update_state(|s| s.locked = true);
    let args = peer.read_set_activity().await;
    assert!(before.elapsed() < Duration::from_secs(1), "not throttled");
    let text = args.to_string();
    assert!(!text.contains("Acme"), "{text}");
    assert!(!text.contains("AmericasM"), "{text}");
    assert!(!text.contains("employee"), "{text}");
    assert_eq!(args["activity"]["details"], "Using AmericanAI");
    h.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn discord_not_running_retries_with_backoff_capped_at_30_s() {
    let discord = FakeDiscord::new(false);
    let h = spawn(
        discord.connector.clone(),
        config(),
        PresenceSettings::default(),
        working(1),
    );
    wait_status(&h, PresenceStatus::NotRunning).await;
    // Attempts at 0, 2, 6, 14, 30, 60 s ...
    sleep(Duration::from_secs(61)).await;
    assert_eq!(discord.attempts(), 6);
    // ... then every 30 s, never faster.
    sleep(Duration::from_secs(30)).await;
    assert_eq!(discord.attempts(), 7);
    sleep(Duration::from_secs(30)).await;
    assert_eq!(discord.attempts(), 8);
    assert_eq!(h.status(), PresenceStatus::NotRunning);

    // Discord starts: picked up within 30 s.
    discord.set_running(true);
    let started = Instant::now();
    let (mut peer, _) = discord.accept_ready().await;
    assert!(started.elapsed() <= Duration::from_secs(30));
    peer.read_set_activity().await;
    wait_status(&h, PresenceStatus::Connected).await;
    h.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn turning_it_off_clears_closes_and_stops_retrying() {
    let discord = FakeDiscord::new(true);
    let h = spawn(
        discord.connector.clone(),
        config(),
        PresenceSettings::default(),
        working(2),
    );
    let (mut peer, _) = discord.accept_ready().await;
    peer.read_set_activity().await;

    h.set_settings(PresenceSettings {
        enabled: false,
        ..PresenceSettings::default()
    });
    let (_, clear) = peer.read().await;
    assert_eq!(clear["args"], json!({"pid": 4242}));
    let (op, _) = peer.read().await;
    assert_eq!(op, Opcode::Close as u32);
    wait_status(&h, PresenceStatus::Off).await;

    sleep(Duration::from_secs(300)).await;
    assert_eq!(discord.attempts(), 1, "no connection attempts while off");

    // On again: connects at once.
    h.set_settings(PresenceSettings::default());
    let (mut peer, _) = discord.accept_ready().await;
    peer.read_set_activity().await;
    assert_eq!(discord.attempts(), 2);
    h.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn starts_off_when_disabled_and_never_connects() {
    let discord = FakeDiscord::new(true);
    let h = spawn(
        discord.connector.clone(),
        config(),
        PresenceSettings {
            enabled: false,
            ..PresenceSettings::default()
        },
        working(2),
    );
    sleep(Duration::from_secs(120)).await;
    assert_eq!(discord.attempts(), 0);
    assert_eq!(h.status(), PresenceStatus::Off);
    h.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn answers_pings_and_survives_refused_updates() {
    let discord = FakeDiscord::new(true);
    let h = spawn(
        discord.connector.clone(),
        config(),
        PresenceSettings::default(),
        working(1),
    );
    let (mut peer, _) = discord.accept_ready().await;
    peer.read_set_activity().await;

    peer.write(
        Opcode::Frame,
        json!({"cmd": "SET_ACTIVITY", "evt": "ERROR", "nonce": "x", "data": {"code": 4000, "message": "bad"}}),
    )
    .await;
    peer.write(Opcode::Ping, json!({"n": 7})).await;
    let (op, pong) = peer.read().await;
    assert_eq!(op, Opcode::Pong as u32);
    assert_eq!(pong, json!({"n": 7}));
    assert_eq!(h.status(), PresenceStatus::Connected);
    h.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn reconnects_after_discord_goes_away_and_shows_the_presence_again() {
    let discord = FakeDiscord::new(true);
    let h = spawn(
        discord.connector.clone(),
        config(),
        PresenceSettings::default(),
        working(1),
    );
    let (mut peer, _) = discord.accept_ready().await;
    peer.read_set_activity().await;

    drop(peer);
    wait_status(&h, PresenceStatus::NotRunning).await;
    let (mut peer, _) = discord.accept_ready().await;
    let args = peer.read_set_activity().await;
    assert_eq!(args["activity"]["state"], "1 employee working");
    wait_status(&h, PresenceStatus::Connected).await;
    h.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn a_refused_handshake_is_reported() {
    let discord = FakeDiscord::new(true);
    let h = spawn(
        discord.connector.clone(),
        config(),
        PresenceSettings::default(),
        working(1),
    );
    let mut peer = discord.accept().await;
    let (op, _) = peer.read().await;
    assert_eq!(op, Opcode::Handshake as u32);
    peer.write(
        Opcode::Close,
        json!({"code": 4000, "message": "Invalid Client ID"}),
    )
    .await;
    wait_status(
        &h,
        PresenceStatus::Refused {
            message: "Invalid Client ID".into(),
        },
    )
    .await;
    h.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn the_preview_matches_what_is_sent() {
    let discord = FakeDiscord::new(true);
    let h = spawn(discord.connector.clone(), config(), detailed(), working(3));
    let (mut peer, _) = discord.accept_ready().await;
    let args = peer.read_set_activity().await;
    assert_eq!(Some(activity_of(&args)), h.preview(&detailed()));
    assert_eq!(
        h.preview(&PresenceSettings {
            enabled: false,
            ..detailed()
        }),
        None
    );
    h.shutdown().await;
}
