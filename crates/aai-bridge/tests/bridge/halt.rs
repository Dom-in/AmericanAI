//! The emergency stop: engaging it on the hub stops every device's work and
//! blocks new dispatch until it is released.

use crate::common::*;
use aai_bridge::BridgeError;
use aai_bridge::InferenceEvent;
use aai_bridge::hub::{HaltReport, HubEvent, WhyUnconfirmed};
use aai_bridge::lease::{BridgeTaskState, DisconnectPolicy, LeaseState, TaskSpec};
use aai_bridge::node::NodeEvent;
use aai_bridge::protocol::{HeldLeaseInfo, Hello, LeaseId, Message, PROTOCOL_MAX, RevokeReason};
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

/// The node's identity on a session that takes messages and answers nothing.
async fn silent_session(hub: &TestHub, node: &TestNode, version: u16) -> RawPeer {
    let hello = Hello {
        max_version: version,
        ..hello(&node.identity, None)
    };
    let (peer, verdict, _) = raw_session(hub, &node.identity, hello).await;
    verdict.unwrap();
    peer
}

async fn paired_node(hub: &TestHub, name: &str) -> TestNode {
    let node = TestNode::new(name, &hub.clock).await;
    pair_fully(hub, &node).await;
    node
}

fn whys(report: &HaltReport) -> Vec<(&str, WhyUnconfirmed)> {
    report
        .unconfirmed
        .iter()
        .map(|d| (d.name.as_str(), d.why))
        .collect()
}

async fn sql(hub: &TestHub, statement: &'static str) {
    sqlx::query(statement).execute(hub.db.pool()).await.unwrap();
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

    let report = hub.hub.halt("owner pressed stop").await;
    assert_eq!(
        report,
        HaltReport {
            leases_revoked: 1,
            devices_told: 1,
            devices_without_halt: 0,
            inference_stopped: 0,
            // It confirmed, and everything is on record.
            ..HaltReport::default()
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
    let report = halting.await.unwrap();

    // The stop counted the lease and took it back itself.
    assert_eq!(report.leases_revoked, 1);
    let leases = hub.hub.leases_for_task(s.task_id).await.unwrap();
    assert_eq!(leases.len(), 1);
    assert_eq!(leases[0].lease_id, lease.lease_id);
    assert_eq!(leases[0].state, LeaseState::Revoked);
    wait_task_state(&hub, s.task_id, BridgeTaskState::Pending).await;
}

/// Whatever the timing: once `halt` returns nothing is leased, the stop took
/// back every lease there was, and the last word each device got is to stop.
/// (Devices are told before the database is asked, so work that was already
/// past its check may follow the first halt; then a second one follows it.)
#[tokio::test]
async fn work_racing_the_stop_never_outlives_it_or_reaches_the_device_after_it() {
    let hub = TestHub::new().await;
    let node = TestNode::new("worker-pc", &hub.clock).await;
    pair_fully(&hub, &node).await;
    disconnect(&hub, &node).await;
    // Version 2: it takes the stop without confirming.
    let mut peer = silent_session(&hub, &node, 2).await;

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
        let report = hub.hub.halt("stop").await;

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
        let mut offered = Vec::new();
        loop {
            match peer.recv().await.expect("session stays open") {
                Message::HeartbeatAck { .. } => break,
                Message::Halt { .. } => halted = true,
                Message::LeaseRevoke { lease_id, .. } => revoked.push(lease_id),
                Message::LeaseOffer(o) => {
                    assert!(!revoked.contains(&o.lease_id), "round {round}");
                    offered.push(o.lease_id);
                    halted = false;
                }
                Message::InferenceRequest { .. } => halted = false,
                _ => {}
            }
        }
        assert!(halted, "round {round}: work followed the last halt");
        assert!(offered.iter().all(|l| revoked.contains(l)), "round {round}");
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

    let report = hub.hub.halt("stop").await;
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
    let report = hub.hub.halt("stop everything").await;
    assert_eq!(report.leases_revoked, 1);
    assert_eq!(report.devices_told, 0);
    assert_eq!(whys(&report), [("laptop", WhyUnconfirmed::Offline)]);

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

    let report = hub.hub.halt("stop").await;
    assert_eq!(report.leases_revoked, 1);
    assert_eq!(report.devices_told, 0);
    assert_eq!(report.devices_without_halt, 1);
    assert_eq!(whys(&report), [("old-node", WhyUnconfirmed::OldVersion)]);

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

#[tokio::test]
async fn devices_are_stopped_even_when_the_database_fails() {
    let hub = TestHub::new().await;
    let node = paired_node(&hub, "worker-pc").await;
    let s = spec(false);
    hub.hub.submit_task(s.clone()).await.unwrap();
    hub.hub.assign_task(s.task_id, node.id()).await.unwrap();
    node.executor.wait_started(1).await;
    wait_held(&node, 1).await;
    for statement in [
        // Only the stop's writes: a failing heartbeat would end the session
        // before the stop and the device could not be told at all.
        "CREATE TRIGGER no_leases BEFORE UPDATE OF state ON bridge_leases WHEN NEW.state = 'revoked' BEGIN SELECT RAISE(FAIL, 'disk full'); END",
        "CREATE TRIGGER no_audit BEFORE INSERT ON bridge_audit WHEN NEW.action = 'emergency_stop' BEGIN SELECT RAISE(FAIL, 'disk full'); END",
    ] {
        sql(&hub, statement).await;
    }

    let report = hub.hub.halt("stop").await;
    node.executor.wait_cancelled(1).await;
    assert_eq!(report.devices_told, 1);
    assert!(report.unconfirmed.is_empty(), "{report:?}");
    // The caller learns what is missing.
    assert_eq!((report.leases_revoked, report.leases_left), (0, 1));
    assert!(report.not_recorded.len() >= 2, "{report:?}");

    // The database works again: stopping once more completes the records.
    sql(&hub, "DROP TRIGGER no_leases").await;
    sql(&hub, "DROP TRIGGER no_audit").await;
    let again = hub.hub.halt("stop").await;
    assert!(again.not_recorded.is_empty(), "{again:?}");
    let leases = hub.hub.leases_for_task(s.task_id).await.unwrap();
    assert_eq!(leases.len(), 1);
    assert!(!leases[0].state.is_live());
    wait_audit(hub.hub.audit(), "emergency_stop", 1).await;
}

/// A locked database holds up the records for seconds, the devices not at all.
#[tokio::test]
async fn devices_are_told_before_the_database_is_asked() {
    let hub = TestHub::new().await;
    let node = paired_node(&hub, "worker-pc").await;
    *node.backend.hold.lock() = true;
    let s = spec(false);
    hub.hub.submit_task(s.clone()).await.unwrap();
    hub.hub.assign_task(s.task_id, node.id()).await.unwrap();
    node.executor.wait_started(1).await;
    wait_held(&node, 1).await;
    let call = hub
        .hub
        .infer(node.id(), "local-llm", json!({ "prompt": "x" }))
        .await
        .unwrap();

    let writer = aai_storage::begin_write(hub.db.pool()).await.unwrap();
    let halting = tokio::spawn({
        let h = hub.hub.clone();
        async move { h.halt("stop").await }
    });
    node.executor.wait_cancelled(1).await;
    assert!(call.collect().await.is_err());
    assert!(!halting.is_finished(), "its records wait for the database");
    writer.rollback().await.unwrap();

    let report = halting.await.unwrap();
    assert_eq!(report.leases_revoked, 1);
    assert!(report.unconfirmed.is_empty(), "{report:?}");
}

#[tokio::test]
async fn devices_that_do_not_answer_hold_nobody_up_and_are_named() {
    let hub = TestHub::new().await;
    let (a, b) = (
        paired_node(&hub, "silent-a").await,
        paired_node(&hub, "silent-b").await,
    );
    for node in [&a, &b] {
        disconnect(&hub, node).await;
    }
    let _peers = (
        silent_session(&hub, &a, PROTOCOL_MAX).await,
        silent_session(&hub, &b, PROTOCOL_MAX).await,
    );
    // This one does not even read: calls fill its queue to the brim.
    let stuck = paired_node(&hub, "stuck").await;
    disconnect(&hub, &stuck).await;
    let _stuck_peer = silent_session(&hub, &stuck, PROTOCOL_MAX).await;
    // It holds work, so it is named even if the hub gives up on its session
    // first (a queue full for longer than `REQUEST_TIMEOUT`).
    let held = spec(false);
    hub.hub.submit_task(held.clone()).await.unwrap();
    hub.hub.assign_task(held.task_id, stuck.id()).await.unwrap();
    let calls: Vec<_> = (0..2000)
        .map(|_| {
            let (h, device) = (hub.hub.clone(), stuck.id());
            tokio::spawn(async move { h.infer(device, "local-llm", json!({})).await })
        })
        .collect();
    tokio::time::sleep(Duration::from_millis(500)).await;

    let good = paired_node(&hub, "worker-pc").await;
    let s = spec(false);
    hub.hub.submit_task(s.clone()).await.unwrap();
    hub.hub.assign_task(s.task_id, good.id()).await.unwrap();
    good.executor.wait_started(1).await;
    wait_held(&good, 1).await;

    let asked = std::time::Instant::now();
    let halting = tokio::spawn({
        let h = hub.hub.clone();
        async move { h.halt("stop").await }
    });
    good.executor.wait_cancelled(1).await;
    assert!(!halting.is_finished(), "the silent ones still have time");
    let report = halting.await.unwrap();
    assert!(
        asked.elapsed() < HALT_TIMEOUT * 2,
        "one limit, not one each"
    );
    let mut found = whys(&report);
    found.sort_by_key(|(name, _)| name.to_string());
    assert_eq!(
        found[..2],
        [
            ("silent-a", WhyUnconfirmed::NoAnswer),
            ("silent-b", WhyUnconfirmed::NoAnswer),
        ]
    );
    let (name, why) = found[2];
    assert_eq!(name, "stuck");
    assert_ne!(why, WhyUnconfirmed::OldVersion);
    assert_eq!(found.len(), 3);
    assert_eq!(report.leases_revoked, 2);
    for call in calls {
        drop(call.await.unwrap());
    }
}

/// The request passed the first look at the flag, then waits for a database
/// connection while the stop cancels what is running. The device does not
/// cancel it itself (version 2, it takes the stop without answering).
#[tokio::test]
async fn a_model_request_under_way_when_the_stop_is_engaged_is_cancelled() {
    let hub = TestHub::new().await;
    let node = paired_node(&hub, "gpu-box").await;
    disconnect(&hub, &node).await;
    let mut peer = silent_session(&hub, &node, 2).await;
    // No words to send: only a cancellation ends it.
    *hub.backend.hold.lock() = true;
    let mut held = Vec::new();
    while let Some(connection) = hub.db.pool().try_acquire() {
        held.push(connection);
    }
    while held.len() < 8 {
        held.push(hub.db.pool().acquire().await.unwrap());
    }

    let request_id = uuid::Uuid::now_v7();
    peer.send(Message::InferenceRequest {
        request_id,
        model: "hub-model".into(),
        payload: json!({ "prompt": "" }),
    })
    .await;
    // Time for the hub to read it and to start waiting for a connection.
    tokio::time::sleep(Duration::from_millis(200)).await;
    let halting = tokio::spawn({
        let h = hub.hub.clone();
        async move { h.halt("stop").await }
    });
    let h = hub.hub.clone();
    eventually("the stop is engaged", || async { h.is_halted() }).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    drop(held);

    let error = peer
        .recv_until("the end of the request", |m| match m {
            Message::InferenceEnd {
                request_id: id,
                error,
                ..
            } if *id == request_id => Some(error.clone()),
            _ => None,
        })
        .await;
    assert!(error.is_some(), "the request outlived the stop");
    halting.await.unwrap();
    tokio::time::sleep(Duration::from_millis(200)).await;
    let backend = &hub.backend;
    assert_eq!(
        *backend.cancelled.lock() as usize,
        backend.served.lock().len(),
        "the model is still working"
    );
}

/// A device comes back while the stop is engaged: the offer it had not seen
/// is not sent again.
#[tokio::test]
async fn an_offer_is_not_sent_again_once_the_stop_is_engaged() {
    let hub = TestHub::new().await;
    let node = paired_node(&hub, "laptop").await;
    disconnect(&hub, &node).await;
    for round in 0..10 {
        let lost = silent_session(&hub, &node, 2).await;
        let s = spec(false);
        hub.hub.submit_task(s.clone()).await.unwrap();
        hub.hub.assign_task(s.task_id, node.id()).await.unwrap();
        lost.close().await;
        let (h, id) = (hub.hub.clone(), node.id());
        eventually("offline", || async { !h.is_online(id) }).await;

        // Back again. Refusing a lease it wrongly reports is put on record,
        // which waits for the other writer, before open offers are looked at.
        let mut peer = silent_session(&hub, &node, 2).await;
        let writer = aai_storage::begin_write(hub.db.pool()).await.unwrap();
        let unknown = HeldLeaseInfo {
            lease_id: LeaseId::new(),
            task_id: TaskId::new(),
            fencing_token: 1,
        };
        peer.send(Message::Reconcile {
            held: vec![unknown],
        })
        .await;
        peer.recv_until("reconcile ack", |m| {
            matches!(m, Message::ReconcileAck { .. }).then_some(())
        })
        .await;
        let halting = tokio::spawn({
            let h = hub.hub.clone();
            async move { h.halt("stop").await }
        });
        peer.recv_until("halt", |m| matches!(m, Message::Halt { .. }).then_some(()))
            .await;
        writer.rollback().await.unwrap();
        assert_eq!(halting.await.unwrap().leases_revoked, 1);
        peer.send(Message::Heartbeat {
            seq: round,
            leases: Vec::new(),
        })
        .await;
        peer.recv_until("heartbeat ack", |m| {
            assert!(!matches!(m, Message::LeaseOffer(_)), "round {round}");
            matches!(m, Message::HeartbeatAck { .. }).then_some(())
        })
        .await;
        peer.close().await;
        let h = hub.hub.clone();
        eventually("offline", || async { !h.is_online(id) }).await;
        hub.hub.resume().await.unwrap();
    }
}

/// More offers at once than the session's queue holds, on a database that is
/// locked for longer than a device may take to read: the device is healthy
/// and keeps its session.
#[tokio::test]
async fn many_offers_on_a_slow_database_do_not_close_the_session() {
    let hub = TestHub::new().await;
    let node = paired_node(&hub, "worker-pc").await;
    let mut events = hub.events();
    let mut tasks = Vec::new();
    for _ in 0..300 {
        let s = spec(false);
        hub.hub.submit_task(s.clone()).await.unwrap();
        tasks.push(s.task_id);
    }
    let writer = aai_storage::begin_write(hub.db.pool()).await.unwrap();
    let offers: Vec<_> = tasks
        .into_iter()
        .map(|task| {
            let (h, device) = (hub.hub.clone(), node.id());
            tokio::spawn(async move { h.assign_task(task, device).await })
        })
        .collect();
    tokio::time::sleep(REQUEST_TIMEOUT + Duration::from_secs(1)).await;
    writer.rollback().await.unwrap();
    for offer in offers {
        match offer.await.unwrap() {
            // Those at the head of the queue waited too long for the lock.
            Ok(_) | Err(BridgeError::Storage(_)) => {}
            Err(e) => panic!("{e}"),
        }
    }
    assert!(hub.hub.is_online(node.id()));
    while let Ok(event) = events.try_recv() {
        assert!(!matches!(event, HubEvent::DeviceOffline { .. }));
    }
}

/// Answers sent before any stop do not count for a later one.
#[tokio::test]
async fn an_answer_sent_in_advance_does_not_confirm_a_later_stop() {
    let hub = TestHub::new().await;
    let node = paired_node(&hub, "laptop").await;
    disconnect(&hub, &node).await;
    let mut peer = silent_session(&hub, &node, PROTOCOL_MAX).await;
    for _ in 0..3 {
        peer.send(Message::HaltAck).await;
    }
    // Read in order: once this is answered the acks were handled.
    peer.send(Message::Heartbeat {
        seq: 1,
        leases: Vec::new(),
    })
    .await;
    peer.recv_until("heartbeat ack", |m| {
        matches!(m, Message::HeartbeatAck { .. }).then_some(())
    })
    .await;
    assert!(
        hub.hub.is_online(node.id()),
        "an early answer is no reason to close"
    );

    let report = hub.hub.halt("stop").await;
    assert_eq!(whys(&report), [("laptop", WhyUnconfirmed::NoAnswer)]);
    // A real answer after it still counts for the next one.
    let halting = tokio::spawn({
        let h = hub.hub.clone();
        async move { h.halt("stop").await }
    });
    // The first halt's answer is late; then the second is answered.
    for _ in 0..2 {
        peer.recv_until("halt", |m| matches!(m, Message::Halt { .. }).then_some(()))
            .await;
        peer.send(Message::HaltAck).await;
    }
    assert!(halting.await.unwrap().unconfirmed.is_empty());
}
