//! The emergency stop: engaging it on the hub stops every device's work and
//! blocks new dispatch until it is released.

use crate::common::*;
use aai_bridge::BridgeError;
use aai_bridge::InferenceEvent;
use aai_bridge::hub::{HaltReport, HubEvent};
use aai_bridge::lease::{BridgeTaskState, DisconnectPolicy, LeaseState, TaskSpec};
use aai_bridge::node::NodeEvent;
use aai_bridge::protocol::{Hello, Message, RevokeReason};
use aai_core::id::TaskId;
use serde_json::json;
use std::time::Duration;

fn spec(auto_assign: bool) -> TaskSpec {
    TaskSpec {
        lease_ttl: Duration::from_secs(60),
        policy: DisconnectPolicy::Reassign {
            grace: Duration::from_secs(10),
        },
        auto_assign,
        ..TaskSpec::new(TaskId::new(), json!({ "goal": "write the report" }))
    }
}

async fn wait_task_state(hub: &TestHub, task: TaskId, state: BridgeTaskState) {
    let h = hub.hub.clone();
    eventually(&format!("task {state:?}"), || async {
        h.task(task).await.unwrap().unwrap().state == state
    })
    .await;
}

async fn wait_held(node: &TestNode, n: usize) {
    let handle = node.node.clone();
    eventually(&format!("{n} held leases"), || async {
        handle.held_leases().await.unwrap().len() == n
    })
    .await;
}

#[tokio::test]
async fn halting_takes_back_every_lease_stops_the_device_and_blocks_dispatch_until_resumed() {
    let hub = TestHub::new().await;
    let node = TestNode::new("worker-pc", &hub.clock).await;
    pair_fully(&hub, &node).await;
    let mut node_events = node.node.subscribe();
    let mut hub_events = hub.events();

    let s = spec(true);
    hub.hub.submit_task(s.clone()).await.unwrap();
    node.executor.wait_started(1).await;
    wait_held(&node, 1).await;

    let report = hub.hub.halt("owner pressed stop").await.unwrap();
    assert_eq!(
        report,
        HaltReport {
            leases_revoked: 1,
            devices_told: 1,
            devices_without_halt: 0,
            inference_stopped: 0,
        }
    );
    assert!(hub.hub.is_halted());
    next_event(&mut hub_events, "halted", |e| match e {
        HubEvent::Halted { reason, .. } => Some(reason.clone()),
        _ => None,
    })
    .await;

    // The device stopped its work and gave the lease back.
    node.executor.wait_cancelled(1).await;
    wait_held(&node, 0).await;
    let (reason, dropped) = next_event(&mut node_events, "node halted", |e| match e {
        NodeEvent::Halted {
            reason,
            leases_dropped,
            ..
        } => Some((reason.clone(), *leases_dropped)),
        _ => None,
    })
    .await;
    assert_eq!(reason, "owner pressed stop");
    // The revocation can arrive before the halt; either way the lease is gone.
    assert!(dropped <= 1);
    wait_audit(node.node.audit(), "halt_received", 1).await;
    wait_audit(hub.hub.audit(), "emergency_stop", 1).await;

    let leases = hub.hub.leases_for_task(s.task_id).await.unwrap();
    assert_eq!(leases.len(), 1);
    assert_eq!(leases[0].state, LeaseState::Revoked);
    wait_task_state(&hub, s.task_id, BridgeTaskState::Pending).await;

    // Nothing is dispatched while stopped: not automatically, not by hand.
    hub.hub.tick().await.unwrap();
    hub.hub.submit_task(spec(true)).await.unwrap();
    assert!(matches!(
        hub.hub.assign_task(s.task_id, node.id()).await,
        Err(BridgeError::Halted)
    ));
    assert!(matches!(
        hub.hub
            .infer(node.id(), "local-llm", json!({ "prompt": "x" }))
            .await,
        Err(BridgeError::Halted)
    ));
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(node.executor.started_count(), 1);
    assert_eq!(hub.hub.leases_for_task(s.task_id).await.unwrap().len(), 1);

    // Released: the auto-assigned tasks go out again and can finish.
    hub.hub.resume().await.unwrap();
    assert!(!hub.hub.is_halted());
    node.executor.wait_started(3).await;
    node.executor.release();
    wait_task_state(&hub, s.task_id, BridgeTaskState::Completed).await;
    wait_audit(hub.hub.audit(), "emergency_stop_released", 1).await;
}

/// The stop is engaged while an offer is between its halt check and its grant.
/// Another writer holds the database, so the offer is stuck exactly there.
#[tokio::test]
async fn an_offer_under_way_when_the_stop_is_engaged_is_taken_back_by_its_sweep() {
    let hub = TestHub::new().await;
    let node = TestNode::new("worker-pc", &hub.clock).await;
    pair_fully(&hub, &node).await;
    let s = spec(false);
    hub.hub.submit_task(s.clone()).await.unwrap();

    let writer = aai_storage::begin_write(hub.db.pool()).await.unwrap();
    // Spawned first, so it runs up to its first database access before `halt`.
    let assigning = tokio::spawn({
        let (h, device) = (hub.hub.clone(), node.id());
        async move { h.assign_task(s.task_id, device).await }
    });
    let halting = tokio::spawn({
        let h = hub.hub.clone();
        async move { h.halt("owner pressed stop").await }
    });
    let h = hub.hub.clone();
    eventually("the stop is engaged", || async { h.is_halted() }).await;
    // Time for a sweep that does not wait for the offer to miss its lease.
    tokio::time::sleep(Duration::from_millis(200)).await;
    writer.rollback().await.unwrap();

    let lease = assigning.await.unwrap().unwrap();
    let report = halting.await.unwrap().unwrap();

    // The stop counted the lease and took it back itself.
    assert_eq!(report.leases_revoked, 1);
    let leases = hub.hub.leases_for_task(s.task_id).await.unwrap();
    assert_eq!(leases.len(), 1);
    assert_eq!(leases[0].lease_id, lease.lease_id);
    assert_eq!(leases[0].state, LeaseState::Revoked);
    wait_task_state(&hub, s.task_id, BridgeTaskState::Pending).await;
}

/// Whatever the timing: once `halt` returns nothing is leased, the stop took
/// back every lease there was, and no work reaches the device after the stop.
#[tokio::test]
async fn work_racing_the_stop_never_outlives_it_or_reaches_the_device_after_it() {
    let hub = TestHub::new().await;
    let node = TestNode::new("worker-pc", &hub.clock).await;
    pair_fully(&hub, &node).await;
    disconnect(&hub, &node).await;
    let mut peer = raw_paired_session(&hub, &node.identity).await;

    for round in 0..25u32 {
        let s = spec(false);
        hub.hub.submit_task(s.clone()).await.unwrap();
        // Two dispatchers that both saw the task pending, and a model call.
        let assigning = [(); 2].map(|()| {
            let (h, device) = (hub.hub.clone(), node.id());
            tokio::spawn(async move { h.assign_task(s.task_id, device).await })
        });
        let inferring = tokio::spawn({
            let (h, device) = (hub.hub.clone(), node.id());
            async move { h.infer(device, "local-llm", json!({ "prompt": "x" })).await }
        });
        // Engage the stop a little later each round (a timer is too coarse).
        let until = std::time::Instant::now() + Duration::from_micros(250) * round;
        while std::time::Instant::now() < until {
            tokio::task::yield_now().await;
        }
        let report = hub.hub.halt("stop").await.unwrap();

        for task in assigning {
            match task.await.unwrap() {
                Ok(_) | Err(BridgeError::Halted | BridgeError::Conflict(_)) => {}
                Err(e) => panic!("round {round}: {e}"),
            }
        }
        match inferring.await.unwrap() {
            Ok(stream) => {
                let ended = tokio::time::timeout(Duration::from_secs(5), stream.collect())
                    .await
                    .expect("a model call outlived the stop");
                assert!(ended.is_err(), "round {round}: {ended:?}");
            }
            Err(BridgeError::Halted) => {}
            Err(e) => panic!("round {round}: {e}"),
        }
        let leases = hub.hub.leases_for_task(s.task_id).await.unwrap();
        assert!(leases.iter().all(|l| l.state == LeaseState::Revoked));
        assert!(leases.len() <= 1, "round {round}: leased again: {leases:?}");
        assert_eq!(report.leases_revoked, leases.len(), "round {round}");

        // What the device saw: nothing to work on after the stop took it back.
        peer.send(Message::Heartbeat {
            seq: u64::from(round),
            leases: Vec::new(),
        })
        .await;
        let (mut revoked, mut halted) = (Vec::new(), false);
        loop {
            match peer.recv().await.expect("session stays open") {
                Message::HeartbeatAck { .. } => break,
                Message::Halt { .. } => halted = true,
                Message::LeaseRevoke { lease_id, .. } => revoked.push(lease_id),
                Message::LeaseOffer(o) => assert!(
                    !halted && !revoked.contains(&o.lease_id),
                    "round {round}: offered after the stop"
                ),
                Message::InferenceRequest { .. } => {
                    assert!(!halted, "round {round}: model called after the stop");
                }
                _ => {}
            }
        }
        assert!(halted);
        hub.hub.resume().await.unwrap();
    }
}

#[tokio::test]
async fn halting_cancels_inference_in_flight_and_refuses_requests_from_nodes() {
    let hub = TestHub::new().await;
    let node = TestNode::new("gpu-box", &hub.clock).await;
    pair_fully(&hub, &node).await;
    *node.backend.hold.lock() = true;

    let mut stream = hub
        .hub
        .infer(node.id(), "local-llm", json!({ "prompt": "one two" }))
        .await
        .unwrap();
    assert!(matches!(
        stream.next().await,
        Some(InferenceEvent::Chunk(_))
    ));
    assert!(matches!(
        stream.next().await,
        Some(InferenceEvent::Chunk(_))
    ));

    let report = hub.hub.halt("stop").await.unwrap();
    assert_eq!(report.inference_stopped, 1);
    match stream.next().await {
        Some(InferenceEvent::Failed(e)) => assert!(e.starts_with("stopped:"), "{e}"),
        other => panic!("expected the call to be stopped, got {other:?}"),
    }
    let backend = node.backend.clone();
    eventually("the device stopped generating", || async {
        *backend.cancelled.lock() == 1
    })
    .await;

    // A node cannot use the hub's models while the stop is engaged.
    let asked = node
        .node
        .infer_via_hub("hub-model", json!({ "prompt": "hello" }))
        .await
        .unwrap()
        .collect()
        .await;
    assert!(asked.is_err(), "{asked:?}");
    assert!(hub.backend.served.lock().is_empty());

    hub.hub.resume().await.unwrap();
    *node.backend.hold.lock() = false;
    let (_, response, _) = hub
        .hub
        .infer(node.id(), "local-llm", json!({ "prompt": "back again" }))
        .await
        .unwrap()
        .collect()
        .await
        .unwrap();
    assert_eq!(response.unwrap()["text"], "back again");
}

#[tokio::test]
async fn a_device_that_was_away_during_the_stop_is_halted_when_it_reconnects() {
    let hub = TestHub::new().await;
    let node = TestNode::new("laptop", &hub.clock).await;
    pair_fully(&hub, &node).await;
    let s = spec(true);
    hub.hub.submit_task(s.clone()).await.unwrap();
    node.executor.wait_started(1).await;
    wait_held(&node, 1).await;

    disconnect(&hub, &node).await;
    let report = hub.hub.halt("stop everything").await.unwrap();
    assert_eq!(report.leases_revoked, 1);
    assert_eq!(report.devices_told, 0);

    let mut node_events = node.node.subscribe();
    reconnect(&hub, &node).await;
    next_event(&mut node_events, "halted on arrival", |e| {
        matches!(e, NodeEvent::Halted { .. }).then_some(())
    })
    .await;
    node.executor.wait_cancelled(1).await;
    wait_held(&node, 0).await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(node.executor.started_count(), 1);
}

#[tokio::test]
async fn a_version_1_device_is_stopped_through_lease_revocation_alone() {
    let hub = TestHub::new().await;
    let node = TestNode::new("old-node", &hub.clock).await;
    pair_fully(&hub, &node).await;
    disconnect(&hub, &node).await;

    let hello = Hello {
        min_version: 1,
        max_version: 1,
        ..hello(&node.identity, None)
    };
    let (mut peer, verdict, reply) = raw_session(&hub, &node.identity, hello).await;
    verdict.unwrap();
    match reply {
        Some(Message::HelloAck(ack)) => assert_eq!(ack.version, 1),
        other => panic!("expected hello_ack, got {other:?}"),
    }

    let s = spec(false);
    hub.hub.submit_task(s.clone()).await.unwrap();
    let lease = hub.hub.assign_task(s.task_id, node.id()).await.unwrap();
    let offered = peer
        .recv_until("offer", |m| match m {
            Message::LeaseOffer(o) => Some(o.lease_id),
            _ => None,
        })
        .await;
    assert_eq!(offered, lease.lease_id);
    peer.send(Message::LeaseAccept {
        lease_id: lease.lease_id,
    })
    .await;
    let h = hub.hub.clone();
    eventually("lease active", || async {
        h.lease(lease.lease_id).await.unwrap().unwrap().state == LeaseState::Active
    })
    .await;

    let report = hub.hub.halt("stop").await.unwrap();
    assert_eq!(report.leases_revoked, 1);
    assert_eq!(report.devices_told, 0);
    assert_eq!(report.devices_without_halt, 1);

    // The revocation reaches it; a halt message (unknown in version 1) never does.
    let mut seen = Vec::new();
    peer.send(Message::Heartbeat {
        seq: 1,
        leases: vec![lease.lease_id],
    })
    .await;
    loop {
        let message = peer.recv().await.expect("session stays open");
        let done = matches!(message, Message::HeartbeatAck { .. });
        seen.push(message);
        if done {
            break;
        }
    }
    assert!(seen.iter().any(|m| matches!(
        m,
        Message::LeaseRevoke {
            reason: RevokeReason::Cancelled,
            ..
        }
    )));
    assert!(!seen.iter().any(|m| matches!(m, Message::Halt { .. })));
    match seen.last() {
        Some(Message::HeartbeatAck { renewed, .. }) => assert!(renewed.is_empty()),
        other => panic!("{other:?}"),
    }
}
