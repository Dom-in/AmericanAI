//! End to end over the real transport: two independent installations (own
//! database, own identity, system clock) talking Noise over TCP on loopback.

use crate::common::*;
use aai_bridge::BridgeError;
use aai_bridge::app::CancelHandle;
use aai_bridge::grants::{FileGrant, GrantSet};
use aai_bridge::hub::{BridgeHub, HubConfig};
use aai_bridge::identity::{DeviceIdentity, MemoryKeyStore};
use aai_bridge::lease::{BridgeTaskState, TaskSpec};
use aai_bridge::node::{BridgeNode, NodeConfig};
use aai_bridge::pairing::PairingTicket;
use aai_bridge::resources::{StaticInventory, SysinfoProbe};
use aai_bridge::transport::Dialer;
use aai_bridge::transport::noise::{self, NoiseConfig, NoiseTcpDialer, NoiseTcpListener};
use aai_core::id::TaskId;
use aai_storage::Db;
use serde_json::json;
use std::sync::Arc;
use std::time::Duration;

struct Installation {
    db: Db,
    identity: DeviceIdentity,
    dir: tempfile::TempDir,
}

async fn installation(name: &str) -> Installation {
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open(&dir.path().join("americanai.db")).await.unwrap();
    let identity = DeviceIdentity::load_or_create(&db, &MemoryKeyStore::new(), name)
        .await
        .unwrap();
    Installation { db, identity, dir }
}

fn transport() -> NoiseConfig {
    NoiseConfig {
        handshake_timeout: Duration::from_secs(5),
        ..NoiseConfig::default()
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_installations_pair_and_cooperate_over_noise_tcp() {
    // ---- the hub machine ----
    let hub_home = installation("headquarters").await;
    let hub = BridgeHub::builder(hub_home.db.clone(), hub_home.identity.clone())
        .config(HubConfig {
            heartbeat_interval: Duration::from_millis(100),
            heartbeat_timeout: Duration::from_secs(5),
            confirm_pairing: false,
            ..HubConfig::default()
        })
        .build()
        .await
        .unwrap();
    let listener = Arc::new(
        NoiseTcpListener::bind(
            "127.0.0.1:0",
            hub_home.identity.private_key().clone(),
            transport(),
        )
        .await
        .unwrap(),
    );
    let hub_addr = listener.local_addr().to_string();
    let serving = {
        let (hub, listener) = (hub.clone(), listener.clone());
        tokio::spawn(async move { hub.serve(listener).await })
    };
    let maintenance = hub.spawn_maintenance(Duration::from_millis(50));

    // ---- the node machine ----
    let node_home = installation("render-box").await;
    let executor = Arc::new(TestExecutor::new("render-box"));
    executor.release();
    let backend = Arc::new(TestBackend::new("local-llm"));
    let inbox = node_home.dir.path().join("inbox");
    std::fs::create_dir_all(&inbox).unwrap();
    let inventory = Arc::new(StaticInventory {
        toolchains: vec!["rust-1.100".into()],
    });
    let node = BridgeNode::builder(node_home.db.clone(), node_home.identity.clone())
        .config(NodeConfig {
            tick_interval: Duration::from_millis(25),
            backoff_base: Duration::from_millis(20),
            backoff_max: Duration::from_millis(200),
            confirm_pairing: false,
            ..NodeConfig::default()
        })
        .executor(executor.clone())
        .inference_backend(backend.clone())
        .resource_probe(Arc::new(SysinfoProbe::new(inventory.clone())))
        .inventory(inventory)
        .build()
        .await
        .unwrap();
    let node_id = node_home.identity.device_id;
    let node_key = node_home.identity.private_key().clone();

    // A paired-looking but unknown device gets nowhere.
    let unpaired = noise::connect(
        &hub_addr,
        &node_key,
        Some(hub_home.identity.public_key),
        &transport(),
    )
    .await
    .unwrap();
    assert!(matches!(
        node.connect(Box::new(unpaired)).await,
        Err(BridgeError::UnknownDevice)
    ));

    // An impostor listening elsewhere with its own key: the pinned dial fails
    // in the transport handshake, before any protocol byte.
    let impostor = DeviceIdentity::ephemeral("impostor").unwrap();
    let fake = NoiseTcpListener::bind("127.0.0.1:0", impostor.private_key().clone(), transport())
        .await
        .unwrap();
    let dial = noise::connect(
        &fake.local_addr().to_string(),
        &node_key,
        Some(hub_home.identity.public_key),
        &transport(),
    )
    .await;
    assert!(matches!(dial, Err(BridgeError::PeerKeyMismatch)));

    // ---- pairing: the ticket crosses between the operators as text ----
    let ticket_text = hub
        .create_pairing_ticket(full_grants())
        .await
        .unwrap()
        .encode();
    let ticket = PairingTicket::parse(&ticket_text).unwrap();
    let connection = noise::connect(&hub_addr, &node_key, Some(ticket.hub_key), &transport())
        .await
        .unwrap();
    let node_grants = full_grants().with_file_transfer(FileGrant {
        root: inbox.clone(),
        max_file_bytes: 1 << 20,
        allow_overwrite: false,
    });
    assert_eq!(
        node.pair(Box::new(connection), &ticket, node_grants)
            .await
            .unwrap(),
        hub_home.identity.device_id
    );
    let h = hub.clone();
    eventually("node online", || async { h.is_online(node_id) }).await;
    assert_eq!(
        hub.device(node_id).await.unwrap().unwrap().public_key,
        node_home.identity.public_key
    );
    assert_eq!(
        node.hubs().await.unwrap()[0].public_key,
        hub_home.identity.public_key
    );

    // The ticket is spent.
    let second = installation("latecomer").await;
    let latecomer = BridgeNode::builder(second.db.clone(), second.identity.clone())
        .build()
        .await
        .unwrap();
    let connection = noise::connect(
        &hub_addr,
        second.identity.private_key(),
        Some(ticket.hub_key),
        &transport(),
    )
    .await
    .unwrap();
    assert!(
        latecomer
            .pair(Box::new(connection), &ticket, GrantSet::default())
            .await
            .is_err()
    );
    assert_eq!(hub.devices().await.unwrap().len(), 1);

    // ---- real resources arrive ----
    eventually("resource report", || async {
        h.resources(node_id).await.unwrap().is_some()
    })
    .await;
    let snapshot = hub.resources(node_id).await.unwrap().unwrap();
    assert!(snapshot.memory.total_bytes > 0 && snapshot.cpu.logical_cores >= 1);
    assert_eq!(snapshot.toolchains, vec!["rust-1.100".to_string()]);

    // ---- a leased task runs remotely ----
    let task = TaskSpec::new(TaskId::new(), json!({ "goal": "render frame 12" }));
    hub.submit_task(task.clone()).await.unwrap();
    eventually("task completed", || async {
        h.task(task.task_id).await.unwrap().unwrap().state == BridgeTaskState::Completed
    })
    .await;
    let done = hub.task(task.task_id).await.unwrap().unwrap();
    assert_eq!(done.completed_by, Some(node_id));
    assert_eq!(done.outcome.unwrap().payload["by"], "render-box");
    assert_eq!(
        executor.started.lock()[0].payload,
        json!({ "goal": "render frame 12" })
    );

    // ---- remote inference with streaming and usage ----
    let (chunks, response, usage) = hub
        .infer(
            node_id,
            "local-llm",
            json!({ "prompt": "hello over the bridge" }),
        )
        .await
        .unwrap()
        .collect()
        .await
        .unwrap();
    assert_eq!(chunks.len(), 4);
    assert_eq!(response.unwrap()["text"], "hello over the bridge");
    assert_eq!(usage.unwrap()["output_tokens"], 4);

    // ---- file transfer, larger than one frame ----
    let data: Vec<u8> = (0..300_000u32).map(|i| (i % 253) as u8).collect();
    let source = hub_home.dir.path().join("weights.bin");
    std::fs::write(&source, &data).unwrap();
    let receipt = hub
        .send_file(node_id, &source, "models/weights.bin", false)
        .await
        .unwrap();
    assert_eq!(receipt.size, 300_000);
    assert_eq!(
        std::fs::read(inbox.join("models").join("weights.bin")).unwrap(),
        data
    );

    // ---- reconnection: the node's run loop keeps the session alive ----
    node.disconnect().await;
    eventually("offline", || async { !h.is_online(node_id) }).await;
    let dialer: Arc<dyn Dialer> = Arc::new(NoiseTcpDialer {
        addr: hub_addr.clone(),
        private: node_key.clone(),
        hub_key: hub_home.identity.public_key,
        config: transport(),
    });
    let (stop, stop_signal) = CancelHandle::new();
    let running = {
        let node = node.clone();
        tokio::spawn(async move { node.run(dialer, stop_signal).await })
    };
    eventually("online through the run loop", || async {
        h.is_online(node_id)
    })
    .await;
    let n = node.clone();
    eventually("heartbeats flow", || async {
        n.heartbeats_acknowledged() >= 2
    })
    .await;

    // The hub drops every session (as a restarting hub would): the node comes back by itself.
    hub.shutdown().await;
    eventually("reconnected", || async {
        h.is_online(node_id) && n.is_connected()
    })
    .await;
    let again = TaskSpec::new(TaskId::new(), json!({ "goal": "after reconnect" }));
    hub.submit_task(again.clone()).await.unwrap();
    eventually("second task completed", || async {
        h.task(again.task_id).await.unwrap().unwrap().state == BridgeTaskState::Completed
    })
    .await;

    // ---- revocation ends the run loop for good ----
    hub.revoke_device(node_id).await.unwrap();
    let ended = tokio::time::timeout(Duration::from_secs(10), running)
        .await
        .expect("run loop must stop after revocation")
        .unwrap();
    assert!(matches!(ended, Err(BridgeError::Revoked)), "{ended:?}");
    assert!(!hub.is_online(node_id));
    stop.cancel();

    // A clean shutdown request ends a run loop without error.
    let fresh = installation("short-lived").await;
    let short = BridgeNode::builder(fresh.db.clone(), fresh.identity.clone())
        .config(NodeConfig {
            backoff_base: Duration::from_millis(10),
            backoff_max: Duration::from_millis(50),
            confirm_pairing: false,
            ..NodeConfig::default()
        })
        .build()
        .await
        .unwrap();
    let ticket = hub
        .create_pairing_ticket(GrantSet::default())
        .await
        .unwrap();
    let connection = noise::connect(
        &hub_addr,
        fresh.identity.private_key(),
        Some(ticket.hub_key),
        &transport(),
    )
    .await
    .unwrap();
    short
        .pair(Box::new(connection), &ticket, GrantSet::default())
        .await
        .unwrap();
    let dialer: Arc<dyn Dialer> = Arc::new(NoiseTcpDialer {
        addr: hub_addr.clone(),
        private: fresh.identity.private_key().clone(),
        hub_key: hub_home.identity.public_key,
        config: transport(),
    });
    let (stop, stop_signal) = CancelHandle::new();
    let running = {
        let short = short.clone();
        tokio::spawn(async move { short.run(dialer, stop_signal).await })
    };
    eventually("short-lived node online", || async {
        h.is_online(fresh.identity.device_id)
    })
    .await;
    stop.cancel();
    tokio::time::timeout(Duration::from_secs(10), running)
        .await
        .expect("run loop must stop on shutdown")
        .unwrap()
        .unwrap();
    eventually("short-lived node offline", || async {
        !h.is_online(fresh.identity.device_id)
    })
    .await;

    maintenance.abort();
    listener.shutdown();
    serving.abort();
    hub_home.db.close().await;
    node_home.db.close().await;
}

#[tokio::test]
async fn a_node_keeps_retrying_an_unreachable_hub_until_told_to_stop() {
    // Nothing listens on this port: bind and drop to get a free one.
    let free = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = free.local_addr().unwrap().to_string();
    drop(free);
    let home = installation("lonely").await;
    let hub_identity = DeviceIdentity::ephemeral("absent hub").unwrap();
    let node = BridgeNode::builder(home.db.clone(), home.identity.clone())
        .config(NodeConfig {
            backoff_base: Duration::from_millis(5),
            backoff_max: Duration::from_millis(20),
            confirm_pairing: false,
            ..NodeConfig::default()
        })
        .build()
        .await
        .unwrap();
    let dialer: Arc<dyn Dialer> = Arc::new(NoiseTcpDialer {
        addr,
        private: home.identity.private_key().clone(),
        hub_key: hub_identity.public_key,
        config: NoiseConfig {
            handshake_timeout: Duration::from_millis(300),
            ..NoiseConfig::default()
        },
    });
    let (stop, stop_signal) = CancelHandle::new();
    let running = {
        let node = node.clone();
        tokio::spawn(async move { node.run(dialer, stop_signal).await })
    };
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(
        !running.is_finished(),
        "an unreachable hub is retried, not fatal"
    );
    assert!(!node.is_connected());
    stop.cancel();
    tokio::time::timeout(Duration::from_secs(5), running)
        .await
        .expect("must stop promptly")
        .unwrap()
        .unwrap();
}
