//! Identity, pairing, revocation and session establishment.

use crate::common::*;
use aai_bridge::BridgeError;
use aai_bridge::clock::ManualClock;
use aai_bridge::error::PairingFailure;
use aai_bridge::grants::{Capability, GrantSet};
use aai_bridge::hub::HubEvent;
use aai_bridge::identity::DeviceIdentity;
use aai_bridge::pairing::PairingTicket;
use aai_bridge::peers::{PeerRole, PeerStatus};
use aai_bridge::protocol::{Hello, Message, PairingRequest, RejectReason};
use aai_bridge::transport::memory;
use aai_core::EventKind;
use aai_core::id::DeviceId;
use std::time::Duration;

async fn audit_reasons(hub: &TestHub, action: &str) -> Vec<String> {
    hub.hub
        .audit()
        .list(Some(action), 100)
        .await
        .unwrap()
        .into_iter()
        .map(|e| e.detail["reason"].as_str().unwrap_or_default().to_string())
        .collect()
}

#[tokio::test]
async fn pairing_persists_both_sides_with_the_chosen_grants_and_starts_a_session() {
    let hub = TestHub::new().await;
    let node = TestNode::new("workstation", &hub.clock).await;
    let mut events = hub.events();
    let mut bus = hub.bus.subscribe();

    // The ticket travels as text between two humans.
    let ticket = hub
        .hub
        .create_pairing_ticket(GrantSet::default().with_run_tasks())
        .await
        .unwrap();
    let ticket = PairingTicket::parse(&ticket.encode()).unwrap();
    let (node_side, hub_side) =
        memory::pair(node.identity.public_key, hub.identity.public_key).unwrap();
    let (accepted, paired) = tokio::join!(
        hub.hub.accept(Box::new(hub_side)),
        node.node.pair(
            Box::new(node_side),
            &ticket,
            GrantSet::default().with_serve_inference()
        )
    );
    assert_eq!(accepted.unwrap(), node.id());
    assert_eq!(paired.unwrap(), hub.identity.device_id);

    let on_hub = hub.hub.device(node.id()).await.unwrap().unwrap();
    assert_eq!(on_hub.public_key, node.identity.public_key);
    assert_eq!(
        (on_hub.role, on_hub.status, on_hub.name.as_str()),
        (PeerRole::Node, PeerStatus::Active, "workstation")
    );
    assert_eq!(
        on_hub.grants.granted(),
        vec![Capability::RunTasks, Capability::ReportResources]
    );
    let on_node = node.node.hubs().await.unwrap();
    assert_eq!(on_node.len(), 1);
    assert_eq!(on_node[0].public_key, hub.identity.public_key);
    assert_eq!(
        on_node[0].grants.granted(),
        vec![Capability::ServeInference, Capability::ReportResources]
    );

    assert!(hub.hub.is_online(node.id()));
    assert!(node.node.is_connected());
    next_event(&mut events, "paired", |e| {
        matches!(e, HubEvent::DevicePaired { device, .. } if *device == node.id()).then_some(())
    })
    .await;
    next_event(&mut events, "online", |e| {
        matches!(e, HubEvent::DeviceOnline { .. }).then_some(())
    })
    .await;
    let event = bus.recv().await.unwrap();
    assert_eq!(event.kind, EventKind::AgentStatusChanged);
    assert_eq!(event.payload["online"], true);

    // Audited on both sides, and the audit trail never contains the ticket.
    wait_audit(hub.hub.audit(), "pairing_code_created", 1).await;
    wait_audit(hub.hub.audit(), "pairing_succeeded", 1).await;
    wait_audit(node.node.audit(), "pairing_succeeded", 1).await;
    let trail = format!("{:?}", hub.hub.audit().list(None, 100).await.unwrap());
    let secret_part = ticket
        .encode()
        .split('-')
        .skip(12)
        .collect::<Vec<_>>()
        .join("");
    assert!(!trail.contains(&secret_part));

    // Paired devices reconnect without any code.
    disconnect(&hub, &node).await;
    reconnect(&hub, &node).await;
    assert!(hub.hub.is_online(node.id()));
}

#[tokio::test]
async fn default_grants_allow_nothing_but_resource_reports() {
    let hub = TestHub::new().await;
    let node = TestNode::new("n", &hub.clock).await;
    pair(&hub, &node, GrantSet::default(), GrantSet::default()).await;
    let on_hub = hub.hub.device(node.id()).await.unwrap().unwrap();
    assert_eq!(on_hub.grants.granted(), vec![Capability::ReportResources]);
    assert!(matches!(
        hub.hub
            .infer(node.id(), "local-llm", serde_json::json!({}))
            .await,
        Err(BridgeError::NotGranted(Capability::ServeInference))
    ));
}

#[tokio::test]
async fn an_unpaired_device_gets_no_session() {
    let hub = TestHub::new().await;
    let stranger = DeviceIdentity::ephemeral("stranger").unwrap();
    let (mut peer, verdict, reply) = raw_session(&hub, &stranger, hello(&stranger, None)).await;
    assert!(matches!(verdict, Err(BridgeError::UnknownDevice)));
    assert!(matches!(
        reply,
        Some(Message::Reject {
            reason: RejectReason::UnknownDevice,
            ..
        })
    ));
    assert!(
        peer.recv().await.is_none(),
        "the hub must close the connection"
    );
    assert!(hub.hub.devices().await.unwrap().is_empty());
    assert_eq!(
        audit_reasons(&hub, "session_rejected").await,
        vec!["unknown device"]
    );

    // The node, for its part, refuses to talk to a hub it never paired with.
    let node = TestNode::new("n", &hub.clock).await;
    let (accepted, connected) = connect(&hub, &node).await;
    assert!(matches!(connected, Err(BridgeError::UnknownDevice)));
    assert!(accepted.is_err());
}

#[tokio::test]
async fn wrong_expired_and_reused_codes_fail() {
    let hub = TestHub::new().await;
    let stranger = DeviceIdentity::ephemeral("stranger").unwrap();

    // Wrong proof for a real code id.
    let ticket = hub
        .hub
        .create_pairing_ticket(GrantSet::default())
        .await
        .unwrap();
    let wrong = PairingRequest {
        code_id: ticket.code_id.clone(),
        proof: "00".repeat(32),
    };
    let (_, verdict, reply) = raw_session(&hub, &stranger, hello(&stranger, Some(wrong))).await;
    assert!(matches!(
        verdict,
        Err(BridgeError::Pairing(PairingFailure::BadProof))
    ));
    // The peer is told nothing specific.
    assert_eq!(
        reply,
        Some(Message::Reject {
            reason: RejectReason::PairingFailed,
            detail: "pairing failed".into()
        })
    );

    // A code that does not exist.
    let unknown = PairingRequest {
        code_id: "ffffffff".into(),
        proof: "00".repeat(32),
    };
    let (_, verdict, _) = raw_session(&hub, &stranger, hello(&stranger, Some(unknown))).await;
    assert!(matches!(
        verdict,
        Err(BridgeError::Pairing(PairingFailure::UnknownCode))
    ));

    // An expired code, presented by an otherwise honest node.
    let late = TestNode::new("late", &hub.clock).await;
    let expired = hub
        .hub
        .create_pairing_ticket(GrantSet::default())
        .await
        .unwrap();
    hub.clock.advance(Duration::from_secs(601));
    let (node_side, hub_side) =
        memory::pair(late.identity.public_key, hub.identity.public_key).unwrap();
    let (accepted, paired) = tokio::join!(
        hub.hub.accept(Box::new(hub_side)),
        late.node
            .pair(Box::new(node_side), &expired, GrantSet::default())
    );
    assert!(matches!(
        accepted,
        Err(BridgeError::Pairing(PairingFailure::Expired))
    ));
    assert!(matches!(paired, Err(BridgeError::Rejected(_))));
    assert!(
        late.node.hubs().await.unwrap().is_empty(),
        "a failed pairing must not persist the hub"
    );

    // A used code cannot pair a second device.
    let first = TestNode::new("first", &hub.clock).await;
    let second = TestNode::new("second", &hub.clock).await;
    let once = hub
        .hub
        .create_pairing_ticket(GrantSet::default())
        .await
        .unwrap();
    let (a, b) = memory::pair(first.identity.public_key, hub.identity.public_key).unwrap();
    let (accepted, paired) = tokio::join!(
        hub.hub.accept(Box::new(b)),
        first.node.pair(Box::new(a), &once, GrantSet::default())
    );
    accepted.unwrap();
    paired.unwrap();
    let (a, b) = memory::pair(second.identity.public_key, hub.identity.public_key).unwrap();
    let (accepted, paired) = tokio::join!(
        hub.hub.accept(Box::new(b)),
        second.node.pair(Box::new(a), &once, GrantSet::default())
    );
    assert!(matches!(
        accepted,
        Err(BridgeError::Pairing(PairingFailure::AlreadyUsed))
    ));
    assert!(paired.is_err());

    let devices = hub.hub.devices().await.unwrap();
    assert_eq!(devices.len(), 1);
    assert_eq!(devices[0].device_id, first.id());
    assert_eq!(
        audit_reasons(&hub, "pairing_failed").await,
        vec![
            "pairing proof did not verify",
            "unknown pairing code",
            "pairing code expired",
            "pairing code already used"
        ]
    );
}

#[tokio::test]
async fn repeated_failures_are_rate_limited() {
    let hub = TestHub::new().await;
    let stranger = DeviceIdentity::ephemeral("stranger").unwrap();
    for _ in 0..10 {
        let guess = PairingRequest {
            code_id: "00000000".into(),
            proof: "11".repeat(32),
        };
        let (_, verdict, _) = raw_session(&hub, &stranger, hello(&stranger, Some(guess))).await;
        assert!(matches!(
            verdict,
            Err(BridgeError::Pairing(PairingFailure::UnknownCode))
        ));
    }
    // Now even a legitimate pairing is refused until the window has passed.
    let node = TestNode::new("n", &hub.clock).await;
    let ticket = hub
        .hub
        .create_pairing_ticket(GrantSet::default())
        .await
        .unwrap();
    let (a, b) = memory::pair(node.identity.public_key, hub.identity.public_key).unwrap();
    let (accepted, _) = tokio::join!(
        hub.hub.accept(Box::new(b)),
        node.node.pair(Box::new(a), &ticket, GrantSet::default())
    );
    assert!(matches!(
        accepted,
        Err(BridgeError::Pairing(PairingFailure::RateLimited))
    ));
    hub.clock.advance(Duration::from_secs(61));
    let (a, b) = memory::pair(node.identity.public_key, hub.identity.public_key).unwrap();
    let (accepted, paired) = tokio::join!(
        hub.hub.accept(Box::new(b)),
        node.node.pair(Box::new(a), &ticket, GrantSet::default())
    );
    accepted.unwrap();
    paired.unwrap();
}

#[tokio::test]
async fn a_man_in_the_middle_cannot_pair_or_relay() {
    let hub = TestHub::new().await;
    let node = TestNode::new("n", &hub.clock).await;
    let attacker = DeviceIdentity::ephemeral("mallory").unwrap();
    let ticket = hub
        .hub
        .create_pairing_ticket(GrantSet::default())
        .await
        .unwrap();

    // The attacker sits between node and hub. Each honest side's transport
    // authenticated the attacker's key, and each channel has its own binding.
    let (node_side, attacker_to_node, attacker_to_hub, hub_side) = memory::intercepted(
        node.identity.public_key,
        attacker.public_key,
        hub.identity.public_key,
    )
    .unwrap();

    // 1. The node sees a key that is not the one in the ticket and stops
    //    before sending anything - in particular before sending its proof.
    let result = node
        .node
        .pair(Box::new(node_side), &ticket, GrantSet::default())
        .await;
    assert!(matches!(result, Err(BridgeError::PeerKeyMismatch)));
    let mut eavesdropper = RawPeer::new(Box::new(attacker_to_node));
    assert!(
        eavesdropper.recv().await.is_none(),
        "nothing may have been sent to the attacker"
    );
    assert!(node.node.hubs().await.unwrap().is_empty());

    // 2. Suppose the attacker somehow obtained a proof the node computed for
    //    the node<->attacker channel, and relays it to the hub on its own
    //    channel while claiming the node's device id.
    use aai_bridge::transport::Connection;
    let stolen_binding = {
        let (a, _b) = memory::pair(node.identity.public_key, attacker.public_key).unwrap();
        a.channel_binding()
    };
    let relayed = PairingRequest {
        code_id: ticket.code_id.clone(),
        proof: ticket
            .node_proof(&stolen_binding, &node.identity.public_key, node.id())
            .unwrap(),
    };
    let mut relay = RawPeer::new(Box::new(attacker_to_hub));
    let hub_handle = hub.hub.clone();
    let accept = tokio::spawn(async move { hub_handle.accept(Box::new(hub_side)).await });
    relay
        .send(Message::Hello(Hello {
            pairing: Some(relayed),
            ..hello(&node.identity, None)
        }))
        .await;
    assert!(matches!(
        relay.recv().await,
        Some(Message::Reject {
            reason: RejectReason::PairingFailed,
            ..
        })
    ));
    assert!(matches!(
        accept.await.unwrap(),
        Err(BridgeError::Pairing(PairingFailure::BadProof))
    ));
    assert!(hub.hub.devices().await.unwrap().is_empty());

    // 3. The honest pairing still works afterwards (the code was not consumed).
    let (a, b) = memory::pair(node.identity.public_key, hub.identity.public_key).unwrap();
    let (accepted, paired) = tokio::join!(
        hub.hub.accept(Box::new(b)),
        node.node.pair(Box::new(a), &ticket, GrantSet::default())
    );
    accepted.unwrap();
    paired.unwrap();
    wait_audit(node.node.audit(), "pairing_failed", 1).await;
}

#[tokio::test]
async fn a_paired_key_cannot_claim_another_device_and_a_fake_hub_is_rejected() {
    let hub = TestHub::new().await;
    let node = TestNode::new("n", &hub.clock).await;
    pair_fully(&hub, &node).await;
    disconnect(&hub, &node).await;

    // Right key, wrong device id.
    let forged = Hello {
        device_id: DeviceId::new(),
        ..hello(&node.identity, None)
    };
    let (_, verdict, reply) = raw_session(&hub, &node.identity, forged).await;
    assert!(matches!(verdict, Err(BridgeError::Rejected(_))));
    assert!(matches!(
        reply,
        Some(Message::Reject {
            reason: RejectReason::IdentityMismatch,
            ..
        })
    ));

    // Right device id, wrong key: the hub has never seen this key.
    let impostor = DeviceIdentity::ephemeral("impostor").unwrap();
    let forged = Hello {
        device_id: node.id(),
        ..hello(&impostor, None)
    };
    let (_, verdict, _) = raw_session(&hub, &impostor, forged).await;
    assert!(matches!(verdict, Err(BridgeError::UnknownDevice)));

    // A different hub key presented to the node: no record, no session.
    let fake_hub = DeviceIdentity::ephemeral("fake hub").unwrap();
    let (node_side, _fake_side) =
        memory::pair(node.identity.public_key, fake_hub.public_key).unwrap();
    assert!(matches!(
        node.node.connect(Box::new(node_side)).await,
        Err(BridgeError::UnknownDevice)
    ));
    assert!(!hub.hub.is_online(node.id()));
}

#[tokio::test]
async fn revoking_on_the_hub_ends_the_session_and_blocks_reconnects() {
    let hub = TestHub::new().await;
    let node = TestNode::new("n", &hub.clock).await;
    pair_fully(&hub, &node).await;
    let mut events = hub.events();

    hub.hub.revoke_device(node.id()).await.unwrap();
    next_event(&mut events, "revoked", |e| {
        matches!(e, HubEvent::DeviceRevoked { .. }).then_some(())
    })
    .await;
    let n = node.node.clone();
    eventually("node session closed", || async { !n.is_connected() }).await;
    assert!(!hub.hub.is_online(node.id()));
    assert_eq!(
        hub.hub.device(node.id()).await.unwrap().unwrap().status,
        PeerStatus::Revoked
    );

    let (accepted, connected) = connect(&hub, &node).await;
    assert!(matches!(accepted, Err(BridgeError::Revoked)));
    assert!(matches!(connected, Err(BridgeError::Revoked)));

    // A new code does not help a revoked key: the operator must forget it first.
    let ticket = hub
        .hub
        .create_pairing_ticket(GrantSet::default())
        .await
        .unwrap();
    let (_, verdict, _) = raw_session(
        &hub,
        &node.identity,
        hello(
            &node.identity,
            Some(PairingRequest {
                code_id: ticket.code_id.clone(),
                proof: "00".repeat(32),
            }),
        ),
    )
    .await;
    assert!(matches!(verdict, Err(BridgeError::Revoked)));

    wait_audit(hub.hub.audit(), "device_revoked", 1).await;
    assert_eq!(
        audit_reasons(&hub, "session_rejected").await,
        vec!["revoked", "revoked"]
    );
    // Nothing is usable any more.
    assert!(matches!(
        hub.hub.infer(node.id(), "m", serde_json::json!({})).await,
        Err(BridgeError::Revoked)
    ));
    assert!(
        hub.hub
            .eligible_nodes(&Default::default())
            .await
            .unwrap()
            .is_empty()
    );

    // Forgetting requires revocation, and then allows a clean new pairing.
    hub.hub.forget_device(node.id()).await.unwrap();
    assert!(hub.hub.device(node.id()).await.unwrap().is_none());
}

#[tokio::test]
async fn revoking_on_the_node_ends_the_session_and_blocks_the_hub() {
    let hub = TestHub::new().await;
    let node = TestNode::new("n", &hub.clock).await;
    pair_fully(&hub, &node).await;
    let hub_id = hub.identity.device_id;

    node.node.revoke_hub(hub_id).await.unwrap();
    let h = hub.hub.clone();
    let id = node.id();
    eventually("hub sees the node offline", || async { !h.is_online(id) }).await;
    assert!(!node.node.is_connected());

    let (_accepted, connected) = connect(&hub, &node).await;
    assert!(matches!(connected, Err(BridgeError::Revoked)));
    assert!(!node.node.is_connected());
    assert!(matches!(
        node.node.forget_hub(DeviceId::new()).await,
        Err(BridgeError::NotFound { .. })
    ));
    node.node.forget_hub(hub_id).await.unwrap();
    assert!(node.node.hubs().await.unwrap().is_empty());
}

#[tokio::test]
async fn incompatible_versions_and_malformed_hellos_are_rejected() {
    let hub = TestHub::new().await;
    let node = TestNode::new("n", &hub.clock).await;
    pair_fully(&hub, &node).await;
    disconnect(&hub, &node).await;

    let future = Hello {
        min_version: 98,
        max_version: 99,
        ..hello(&node.identity, None)
    };
    let (_, verdict, reply) = raw_session(&hub, &node.identity, future).await;
    assert!(matches!(
        verdict,
        Err(BridgeError::VersionMismatch { theirs_min: 98, .. })
    ));
    assert!(matches!(
        reply,
        Some(Message::Reject {
            reason: RejectReason::VersionMismatch,
            ..
        })
    ));

    // Something other than a hello as the first message.
    let (peer_side, hub_side) =
        memory::pair(node.identity.public_key, hub.identity.public_key).unwrap();
    let mut peer = RawPeer::new(Box::new(peer_side));
    let hub_handle = hub.hub.clone();
    let accept = tokio::spawn(async move { hub_handle.accept(Box::new(hub_side)).await });
    peer.send(Message::Heartbeat {
        seq: 1,
        leases: vec![],
    })
    .await;
    assert!(matches!(
        peer.recv().await,
        Some(Message::Reject {
            reason: RejectReason::Malformed,
            ..
        })
    ));
    assert!(matches!(
        accept.await.unwrap(),
        Err(BridgeError::Protocol(_))
    ));

    // Bytes that are not a message at all.
    let (peer_side, hub_side) =
        memory::pair(node.identity.public_key, hub.identity.public_key).unwrap();
    let mut peer = RawPeer::new(Box::new(peer_side));
    let hub_handle = hub.hub.clone();
    let accept = tokio::spawn(async move { hub_handle.accept(Box::new(hub_side)).await });
    peer.send_bytes(b"\x00\x01\x02 definitely not json").await;
    assert!(matches!(
        peer.recv().await,
        Some(Message::Reject {
            reason: RejectReason::Malformed,
            ..
        })
    ));
    assert!(accept.await.unwrap().is_err());

    // A client that connects and says nothing is dropped after the handshake timeout.
    let (peer_side, hub_side) =
        memory::pair(node.identity.public_key, hub.identity.public_key).unwrap();
    let _silent = RawPeer::new(Box::new(peer_side));
    let started = std::time::Instant::now();
    assert!(matches!(
        hub.hub.accept(Box::new(hub_side)).await,
        Err(BridgeError::Timeout(_))
    ));
    assert!(started.elapsed() < Duration::from_secs(4));
    assert!(!hub.hub.is_online(node.id()));
}

#[tokio::test]
async fn sessions_time_out_are_replaced_and_survive_garbage_by_closing() {
    let hub = TestHub::new().await;
    let node = TestNode::new("n", &hub.clock).await;
    pair_fully(&hub, &node).await;
    let mut events = hub.events();
    let mut bus = hub.bus.subscribe();

    // Heartbeats keep the session alive across more than the timeout.
    for round in 1..=5u64 {
        hub.clock.advance(Duration::from_secs(10));
        node.node.tick().await.unwrap();
        let n = node.node.clone();
        eventually("heartbeat acknowledged", || async {
            n.heartbeats_acknowledged() >= round
        })
        .await;
        hub.hub.tick().await.unwrap();
        assert!(hub.hub.is_online(node.id()));
    }

    // Silence: the hub drops the session and marks the device offline.
    hub.clock.advance(Duration::from_secs(31));
    hub.hub.tick().await.unwrap();
    assert!(!hub.hub.is_online(node.id()));
    next_event(&mut events, "offline", |e| {
        matches!(e, HubEvent::DeviceOffline { device } if *device == node.id()).then_some(())
    })
    .await;
    let offline = loop {
        let event = bus.recv().await.unwrap();
        if event.kind == EventKind::AgentStatusChanged && event.payload["online"] == false {
            break event;
        }
    };
    assert_eq!(offline.payload["device_id"], node.id().to_string());
    assert_eq!(
        offline.payload["agents"][0], "agent-7",
        "the device's agents go offline with it"
    );
    assert!(!hub.hub.device(node.id()).await.unwrap().unwrap().online);
    wait_audit(hub.hub.audit(), "session_timed_out", 1).await;
    let n = node.node.clone();
    eventually("node notices", || async { !n.is_connected() }).await;

    // The node, too, gives up on a hub that went silent.
    reconnect(&hub, &node).await;
    node.node.heartbeat_now().await.unwrap();
    let n = node.node.clone();
    eventually("session settled", || async {
        n.heartbeats_acknowledged() >= 1
    })
    .await;
    node.clock.advance(Duration::from_secs(31));
    node.node.tick().await.unwrap();
    assert!(!node.node.is_connected());
    wait_audit(node.node.audit(), "session_timed_out", 1).await;
    let (h, id) = (hub.hub.clone(), node.id());
    eventually("hub notices", || async { !h.is_online(id) }).await;

    // A second connection from the same device replaces the first.
    reconnect(&hub, &node).await;
    let mut twin = raw_paired_session(&hub, &node.identity).await;
    assert!(
        hub.hub.is_online(node.id()),
        "replacing a session must not mark the device offline"
    );
    let n = node.node.clone();
    eventually("old session closed", || async { !n.is_connected() }).await;
    assert!(hub.hub.is_online(node.id()));

    // Garbage inside an established session ends it.
    twin.send_bytes(b"{\"type\":\"run_shell\",\"cmd\":\"format c:\"}")
        .await;
    let h = hub.hub.clone();
    eventually("session closed after garbage", || async {
        !h.is_online(id)
    })
    .await;
    // So does a message only a hub may send.
    let mut confused = raw_paired_session(&hub, &node.identity).await;
    confused
        .send(Message::ResultAck {
            lease_id: aai_bridge::protocol::LeaseId::new(),
            accepted: true,
            reason: None,
        })
        .await;
    eventually("session closed after role confusion", || async {
        !h.is_online(id)
    })
    .await;
}

#[tokio::test]
async fn independent_clocks_do_not_affect_pairing_on_the_node() {
    // The node's clock is irrelevant for code expiry: only the hub decides.
    let hub = TestHub::new().await;
    let far_future = ManualClock::default();
    far_future.advance(Duration::from_secs(86_400 * 365));
    let node = TestNode::new("n", &far_future).await;
    pair(&hub, &node, GrantSet::default(), GrantSet::default()).await;
    assert!(node.node.is_connected());
}
