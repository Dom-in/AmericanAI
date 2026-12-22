//! What a pairing is worth before the owner confirmed it, and how fast a
//! removal, a withdrawn grant or this side's own stop takes hold.

use crate::common::*;
use aai_bridge::BridgeError;
use aai_bridge::grants::{Capability, GrantSet};
use aai_bridge::hub::HubEvent;
use aai_bridge::pairing::check_number;
use aai_bridge::peers::PeerStatus;
use aai_bridge::protocol::{MAX_FRAME_BYTES, Message, PROTOCOL_MAX, RejectReason};
use aai_bridge::transport::memory;
use serde_json::json;
use std::time::Duration;

const PROMPT: &str = "one two";

fn models() -> GrantSet {
    GrantSet::default().with_serve_inference()
}

async fn infer(hub: &TestHub, node: &TestNode, prompt: &str) -> aai_bridge::BridgeResult<()> {
    hub.hub
        .infer(node.id(), "local-llm", json!({ "prompt": prompt }))
        .await?
        .collect()
        .await
        .map(|_| ())
}

#[tokio::test]
async fn an_unconfirmed_pairing_allows_nothing_until_both_owners_confirm() {
    let hub = TestHub::confirming().await;
    let node = TestNode::confirming("n", &hub.clock).await;
    pair(&hub, &node, models(), models()).await;
    let hub_id = hub.identity.device_id;

    // Both screens show the same number, made from the keys each side pinned.
    let on_hub = hub.hub.device(node.id()).await.unwrap().unwrap();
    let on_node = node.node.hubs().await.unwrap().remove(0);
    assert!(!on_hub.is_trusted() && !on_node.is_trusted());
    assert_eq!(
        check_number(&hub.identity.public_key, &on_hub.public_key),
        check_number(&on_node.public_key, &node.identity.public_key)
    );

    let refused = infer(&hub, &node, PROMPT).await;
    assert!(matches!(
        refused,
        Err(BridgeError::NotGranted(Capability::ServeInference))
    ));
    assert!(hub.hub.models().await.unwrap().is_empty());

    // Confirmed on the hub only: the node still refuses.
    assert!(hub.hub.confirm_device(node.id()).await.unwrap());
    assert!(!hub.hub.confirm_device(node.id()).await.unwrap());
    let refused = infer(&hub, &node, PROMPT).await;
    assert!(is_refused(&refused.unwrap_err()));
    assert!(node.backend.served.lock().is_empty());

    assert!(node.node.confirm_hub(hub_id).await.unwrap());
    infer(&hub, &node, PROMPT).await.unwrap();
    eventually("the models are listed", || async {
        hub.hub.models().await.unwrap().len() == 1
    })
    .await;
    wait_audit(hub.hub.audit(), "pairing_confirmed", 1).await;
    wait_audit(node.node.audit(), "pairing_confirmed", 1).await;
}

/// The node's owner is usually quicker: its model list was refused then, so
/// the hub has to ask for it again.
#[tokio::test]
async fn models_arrive_whichever_side_allows_them_last() {
    let hub = TestHub::confirming().await;
    let node = TestNode::confirming("n", &hub.clock).await;
    pair(&hub, &node, GrantSet::default(), GrantSet::default()).await;
    let hub_id = hub.identity.device_id;
    node.node.confirm_hub(hub_id).await.unwrap();
    hub.hub.confirm_device(node.id()).await.unwrap();

    node.node.set_hub_grants(hub_id, models()).await.unwrap();
    let audit = hub.hub.audit();
    eventually("the list was refused", || async {
        let refused = audit.list(Some("request_refused"), 100).await.unwrap();
        refused
            .iter()
            .any(|r| r.detail["request"] == "models_advertise")
    })
    .await;
    hub.hub.set_grants(node.id(), models()).await.unwrap();
    let listed = |n: usize| {
        let hub = hub.hub.clone();
        async move {
            eventually("model list", || async {
                hub.models().await.unwrap().len() == n
            })
            .await;
        }
    };
    listed(1).await;

    // Switched off and on again on the node.
    node.node
        .set_hub_grants(hub_id, GrantSet::default())
        .await
        .unwrap();
    listed(0).await;
    node.node.set_hub_grants(hub_id, models()).await.unwrap();
    listed(1).await;
}

#[tokio::test]
async fn a_pairing_nobody_confirms_is_removed() {
    let hub = TestHub::confirming().await;
    let node = TestNode::confirming("n", &hub.clock).await;
    pair(&hub, &node, models(), models()).await;
    let confirmed = TestNode::confirming("other", &hub.clock).await;
    pair(&hub, &confirmed, models(), models()).await;
    hub.hub.confirm_device(confirmed.id()).await.unwrap();

    hub.clock.advance(Duration::from_secs(599));
    hub.hub.tick().await.unwrap();
    assert_eq!(hub.hub.devices().await.unwrap().len(), 2);
    hub.clock.advance(Duration::from_secs(1));
    hub.hub.tick().await.unwrap();
    let left = hub.hub.devices().await.unwrap();
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].device_id, confirmed.id());
    assert!(!hub.hub.is_online(node.id()));
    wait_audit(hub.hub.audit(), "pairing_not_confirmed", 1).await;

    node.node.tick().await.unwrap();
    assert!(node.node.hubs().await.unwrap().is_empty());
}

#[tokio::test]
async fn a_withdrawn_grant_stops_what_is_running_on_either_side() {
    let hub = TestHub::new().await;
    let node = TestNode::new("n", &hub.clock).await;
    pair_fully(&hub, &node).await;
    let hub_id = hub.identity.device_id;
    *node.backend.hold.lock() = true;

    for (round, on_hub) in [(1, true), (2, false)] {
        let mut call = hub
            .hub
            .infer(node.id(), "local-llm", json!({ "prompt": "" }))
            .await
            .unwrap();
        eventually("the node works on it", || async {
            node.backend.served.lock().len() == round
        })
        .await;
        if on_hub {
            hub.hub
                .set_grants(node.id(), GrantSet::default())
                .await
                .unwrap();
        } else {
            node.node
                .set_hub_grants(hub_id, GrantSet::default())
                .await
                .unwrap();
        }
        let end = tokio::time::timeout(Duration::from_secs(5), call.next()).await;
        assert!(
            matches!(end, Ok(Some(aai_bridge::InferenceEvent::Failed(_)))),
            "{end:?}"
        );
        eventually("the node stopped", || async {
            *node.backend.cancelled.lock() as usize == round
        })
        .await;
        hub.hub.set_grants(node.id(), full_grants()).await.unwrap();
    }
}

/// The peer does not read a byte: neither the connection nor the call that
/// removes it may wait for it.
#[tokio::test]
async fn removing_a_device_that_does_not_read_is_immediate() {
    let hub = TestHub::new().await;
    let node = TestNode::new("n", &hub.clock).await;
    pair_fully(&hub, &node).await;
    disconnect(&hub, &node).await;
    let mut events = hub.events();
    let _silent = raw_paired_session(&hub, &node.identity).await;
    // More than the connection buffers, so the writer is stuck in a write.
    let mut calls = Vec::new();
    for _ in 0..100 {
        let call = hub
            .hub
            .infer(node.id(), "m", json!({ "prompt": "x".repeat(100_000) }))
            .await;
        calls.push(call.unwrap());
    }
    let started = std::time::Instant::now();
    hub.hub.revoke_device(node.id()).await.unwrap();
    assert!(!hub.hub.is_online(node.id()));
    assert!(
        started.elapsed() < REQUEST_TIMEOUT,
        "{:?}",
        started.elapsed()
    );
    for mut call in calls {
        assert!(call.next().await.is_some());
    }
    next_event(&mut events, "revoked", |e| {
        matches!(e, HubEvent::DeviceRevoked { .. }).then_some(())
    })
    .await;
}

#[tokio::test]
async fn a_closed_hub_takes_no_connection_and_a_stopped_node_makes_none() {
    let hub = TestHub::new().await;
    let node = TestNode::new("n", &hub.clock).await;
    pair_fully(&hub, &node).await;

    node.node.stop_now();
    assert!(!node.node.is_connected());
    let (_, connected) = connect(&hub, &node).await;
    assert!(matches!(connected, Err(BridgeError::Halted)));
    node.node.allow_again();
    reconnect(&hub, &node).await;

    hub.hub.close();
    assert!(!hub.hub.is_online(node.id()));
    let (accepted, _) = connect(&hub, &node).await;
    assert!(matches!(accepted, Err(BridgeError::Closed)));
    hub.hub.open();
    reconnect(&hub, &node).await;

    hub.hub.stop_now();
    assert!(matches!(
        infer(&hub, &node, PROMPT).await,
        Err(BridgeError::Halted)
    ));
    let (accepted, _) = connect(&hub, &node).await;
    assert!(accepted.is_err());
}

/// Removed on its own side only, a device can come back with a new code; the
/// old record alone does not let it change anything.
#[tokio::test]
async fn a_device_removed_on_its_own_side_pairs_again_only_with_a_new_code() {
    let hub = TestHub::confirming().await;
    let node = TestNode::confirming("n", &hub.clock).await;
    pair(&hub, &node, models(), models()).await;
    hub.hub.confirm_device(node.id()).await.unwrap();
    let hub_id = hub.identity.device_id;
    node.node.revoke_hub(hub_id).await.unwrap();
    node.node.forget_hub(hub_id).await.unwrap();

    // A made-up code does not touch the record.
    let mut other = TestHub::confirming().await;
    let foreign = other.hub.create_pairing_ticket(models()).await.unwrap();
    let (node_side, hub_side) =
        memory::pair(node.identity.public_key, hub.identity.public_key).unwrap();
    let binding = aai_bridge::transport::Connection::channel_binding(&node_side);
    let request = aai_bridge::protocol::PairingRequest {
        code_id: foreign.code_id.clone(),
        proof: foreign
            .node_proof(&binding, &node.identity.public_key, node.id())
            .unwrap(),
    };
    let mut raw = RawPeer::new(Box::new(node_side));
    raw.send(Message::Hello(hello(&node.identity, Some(request))))
        .await;
    assert!(hub.hub.accept(Box::new(hub_side)).await.is_err());
    assert!(matches!(
        raw.recv().await,
        Some(Message::Reject {
            reason: RejectReason::PairingFailed,
            ..
        })
    ));
    let before = hub.hub.device(node.id()).await.unwrap().unwrap();
    assert!(before.is_trusted() && before.grants.serve_inference);
    other.restart().await;

    // A real one starts over: unconfirmed, with the grants of the new code.
    pair(&hub, &node, GrantSet::default(), GrantSet::default()).await;
    let after = hub.hub.device(node.id()).await.unwrap().unwrap();
    assert_eq!(after.status, PeerStatus::Active);
    assert!(!after.is_trusted() && !after.grants.serve_inference);
    assert_eq!(hub.hub.devices().await.unwrap().len(), 1);
}

#[tokio::test]
async fn strangers_cannot_flood_the_audit_trail() {
    let hub = TestHub::new().await;
    let stranger = TestNode::new("s", &hub.clock).await;
    let knock = || async {
        let (_, verdict, _) =
            raw_session(&hub, &stranger.identity, hello(&stranger.identity, None)).await;
        assert!(matches!(verdict, Err(BridgeError::UnknownDevice)));
    };
    for _ in 0..30 {
        knock().await;
    }
    let audit = hub.hub.audit();
    assert_eq!(audit.count("session_rejected").await.unwrap(), 20);
    hub.clock.advance(Duration::from_secs(60));
    knock().await;
    let rows = audit.list(Some("session_rejected"), 100).await.unwrap();
    assert_eq!(rows.len(), 21);
    assert_eq!(rows[20].detail["not_recorded_before"], 10);
}

#[tokio::test]
async fn too_much_for_one_message_fails_the_call_and_not_the_session() {
    let hub = TestHub::new().await;
    let node = TestNode::new("n", &hub.clock).await;
    pair_fully(&hub, &node).await;
    let big = "x".repeat(MAX_FRAME_BYTES);
    assert!(matches!(
        infer(&hub, &node, &big).await,
        Err(BridgeError::FrameTooLarge { .. })
    ));
    // The request fits exactly; the answer repeats the prompt and adds usage.
    let request = |prompt: String| Message::InferenceRequest {
        request_id: uuid::Uuid::now_v7(),
        model: "local-llm".into(),
        payload: json!({ "prompt": prompt }),
    };
    let around = request(String::new()).encode().unwrap().len();
    let full = "x".repeat(MAX_FRAME_BYTES - around);
    let error = infer(&hub, &node, &full).await.unwrap_err();
    assert!(error.to_string().contains("too large"), "{error}");
    infer(&hub, &node, PROMPT).await.unwrap();
    assert!(hub.hub.is_online(node.id()));
}

/// Older devices do not know the request for models; they must not get it.
#[tokio::test]
async fn an_older_device_is_not_asked_for_its_models() {
    let hub = TestHub::new().await;
    let node = TestNode::new("n", &hub.clock).await;
    pair(&hub, &node, GrantSet::default(), models()).await;
    disconnect(&hub, &node).await;
    for (version, asked) in [(3, false), (PROTOCOL_MAX, true)] {
        hub.hub
            .set_grants(node.id(), GrantSet::default())
            .await
            .unwrap();
        let mut old = hello(&node.identity, None);
        old.max_version = version;
        let (mut raw, verdict, _) = raw_session(&hub, &node.identity, old).await;
        verdict.unwrap();
        hub.hub.set_grants(node.id(), models()).await.unwrap();
        // Messages arrive in order: whatever was asked comes before this.
        let _call = hub.hub.infer(node.id(), "m", json!({})).await.unwrap();
        let mut got = false;
        raw.recv_until("the call", |m| {
            got |= matches!(m, Message::ModelsRequest);
            matches!(m, Message::InferenceRequest { .. }).then_some(())
        })
        .await;
        assert_eq!(got, asked, "version {version}");
    }
}
