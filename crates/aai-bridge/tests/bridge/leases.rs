//! Remote task execution under leases: the races that must never produce a
//! duplicate accepted result.

use crate::common::*;
use aai_bridge::BridgeError;
use aai_bridge::clock::ManualClock;
use aai_bridge::grants::GrantSet;
use aai_bridge::hub::HubEvent;
use aai_bridge::lease::{BridgeTaskState, DisconnectPolicy, LeaseState, TaskSpec};
use aai_bridge::node::NodeEvent;
use aai_bridge::protocol::{
    HeldLeaseInfo, LeaseId, LeaseOffer, Message, Requirements, RevokeReason, TaskOutcome,
    TaskOutcomeStatus, TaskUpdate,
};
use aai_core::EventKind;
use aai_core::id::TaskId;
use serde_json::json;
use std::time::Duration;

/// 60 s renewal window, reassignment 10 s after that.
fn spec() -> TaskSpec {
    TaskSpec {
        lease_ttl: Duration::from_secs(60),
        policy: DisconnectPolicy::Reassign {
            grace: Duration::from_secs(10),
        },
        ..TaskSpec::new(TaskId::new(), json!({ "goal": "cargo build" }))
    }
}

async fn states(hub: &TestHub, task: TaskId) -> Vec<LeaseState> {
    hub.hub
        .leases_for_task(task)
        .await
        .unwrap()
        .into_iter()
        .map(|l| l.state)
        .collect()
}

/// The invariant behind everything: never more than one live lease per task.
async fn assert_single_live_lease(hub: &TestHub, task: TaskId) {
    let live = states(hub, task)
        .await
        .into_iter()
        .filter(|s| s.is_live())
        .count();
    assert!(live <= 1, "{live} live leases for one task");
}

async fn wait_task_state(hub: &TestHub, task: TaskId, state: BridgeTaskState) {
    let h = hub.hub.clone();
    eventually(&format!("task {state:?}"), || async {
        h.task(task).await.unwrap().unwrap().state == state
    })
    .await;
}

async fn wait_lease_state(hub: &TestHub, task: TaskId, state: LeaseState) {
    let h = hub.hub.clone();
    eventually(&format!("lease {state:?}"), || async {
        h.leases_for_task(task)
            .await
            .unwrap()
            .last()
            .is_some_and(|l| l.state == state)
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

/// Send a heartbeat and wait until the hub acknowledged it.
async fn heartbeat(node: &TestNode) {
    let before = node.node.heartbeats_acknowledged();
    node.node.heartbeat_now().await.unwrap();
    let handle = node.node.clone();
    eventually("heartbeat acknowledged", || async {
        handle.heartbeats_acknowledged() > before
    })
    .await;
}

#[tokio::test]
async fn a_task_is_leased_executed_reported_and_completed() {
    let hub = TestHub::new().await;
    let node = TestNode::new("builder", &hub.clock).await;
    pair_fully(&hub, &node).await;
    let mut events = hub.events();
    let mut bus = hub.bus.subscribe();
    let mut node_events = node.node.subscribe();

    let s = spec();
    hub.hub.submit_task(s.clone()).await.unwrap();
    let (lease, token) = next_event(&mut events, "granted", |e| match e {
        HubEvent::LeaseGranted {
            lease,
            fencing_token,
            device,
            ..
        } if *device == node.id() => Some((*lease, *fencing_token)),
        _ => None,
    })
    .await;
    assert_eq!(token, 1);
    next_event(&mut events, "accepted", |e| {
        matches!(e, HubEvent::LeaseAccepted { .. }).then_some(())
    })
    .await;

    // Status, progress and log lines stream to the hub while the task runs.
    let mut seen = Vec::new();
    while seen.len() < 3 {
        seen.push(
            next_event(&mut events, "update", |e| match e {
                HubEvent::TaskUpdate { update, .. } => Some(update.clone()),
                _ => None,
            })
            .await,
        );
    }
    assert_eq!(
        seen[0],
        TaskUpdate::Status {
            state: "WORKING".into()
        }
    );
    assert!(
        matches!(&seen[1], TaskUpdate::Progress { fraction, .. } if (*fraction - 0.5).abs() < f32::EPSILON)
    );
    assert_eq!(
        seen[2],
        TaskUpdate::Log {
            level: "info".into(),
            line: "compiling".into()
        }
    );
    let live = hub.hub.live_lease(s.task_id).await.unwrap().unwrap();
    assert_eq!(
        (live.state, live.status.as_deref(), live.progress),
        (LeaseState::Active, Some("WORKING"), Some(0.5))
    );
    let started = node.executor.started.lock()[0].clone();
    assert_eq!(
        (started.task_id, started.fencing_token, started.resumed),
        (s.task_id, 1, false)
    );
    assert_eq!(started.payload, json!({ "goal": "cargo build" }));

    node.executor.release();
    let outcome = next_event(&mut events, "finished", |e| match e {
        HubEvent::TaskFinished {
            outcome, lease: l, ..
        } if *l == lease => Some(outcome.clone()),
        _ => None,
    })
    .await;
    assert_eq!(outcome.status, TaskOutcomeStatus::Completed);
    assert_eq!(outcome.payload["by"], "builder");
    let task = hub.hub.task(s.task_id).await.unwrap().unwrap();
    assert_eq!(
        (task.state, task.completed_by, task.outcome),
        (BridgeTaskState::Completed, Some(node.id()), Some(outcome))
    );
    assert_eq!(states(&hub, s.task_id).await, vec![LeaseState::Completed]);

    // The node forgets the lease once the hub acknowledged the result.
    next_event(&mut node_events, "ack", |e| {
        matches!(e, NodeEvent::ResultAcknowledged { accepted: true, .. }).then_some(())
    })
    .await;
    wait_held(&node, 0).await;

    // Audited, and visible to the rest of the application through core events.
    wait_audit(hub.hub.audit(), "lease_granted", 1).await;
    wait_audit(hub.hub.audit(), "lease_result_accepted", 1).await;
    wait_audit(node.node.audit(), "lease_accepted", 1).await;
    let mut kinds = Vec::new();
    while let Ok(event) = bus.try_recv() {
        if event.payload["task_id"] == s.task_id.to_string() {
            kinds.push((event.kind, event.payload["state"].clone()));
        }
    }
    assert_eq!(
        kinds,
        vec![
            (EventKind::TaskAssigned, json!(null)),
            (EventKind::TaskStatusChanged, json!("COMPLETED"))
        ]
    );
    // The durable event log has them too.
    let logged = hub.db.events().recent(50).await.unwrap();
    assert!(logged.iter().any(
        |e| e.kind == EventKind::TaskAssigned && e.payload["task_id"] == s.task_id.to_string()
    ));
}

#[tokio::test]
async fn nodes_without_the_declared_environment_decline_and_are_not_asked_again() {
    let hub = TestHub::new().await;
    let plain = TestNode::with_toolchains("plain", &hub.clock, &["rust-1.100"]).await;
    pair_fully(&hub, &plain).await;
    let mut events = hub.events();

    // The hub has no resource report saying otherwise yet, so it may try the
    // node; the node itself checks the declared toolchain and declines.
    let s = TaskSpec {
        requirements: Requirements {
            toolchains: vec!["msvc-2022".into()],
            ..Default::default()
        },
        auto_assign: false,
        ..spec()
    };
    hub.hub.submit_task(s.clone()).await.unwrap();
    hub.hub.assign_task(s.task_id, plain.id()).await.unwrap();
    let reason = next_event(&mut events, "declined", |e| match e {
        HubEvent::LeaseDeclined { reason, .. } => Some(reason.clone()),
        _ => None,
    })
    .await;
    assert_eq!(reason, "toolchain msvc-2022 is not installed");
    assert_eq!(plain.executor.started_count(), 0);
    assert_eq!(
        hub.hub.task(s.task_id).await.unwrap().unwrap().state,
        BridgeTaskState::Pending
    );
    wait_audit(hub.hub.audit(), "lease_declined", 1).await;

    // The executor's own verdict is honoured as well.
    *plain.executor.refuse.lock() = Some("GPU is busy".into());
    let auto = spec();
    hub.hub.submit_task(auto.clone()).await.unwrap();
    wait_lease_state(&hub, auto.task_id, LeaseState::Declined).await;
    // Auto-assignment does not hammer a node that said no.
    for _ in 0..3 {
        hub.hub.tick().await.unwrap();
    }
    assert_eq!(states(&hub, auto.task_id).await, vec![LeaseState::Declined]);

    // A node with the toolchain gets both tasks; tokens moved on.
    let equipped =
        TestNode::with_toolchains("equipped", &hub.clock, &["rust-1.100", "msvc-2022"]).await;
    pair_fully(&hub, &equipped).await;
    hub.hub.assign_task(s.task_id, equipped.id()).await.unwrap();
    hub.hub.tick().await.unwrap();
    equipped.executor.wait_started(2).await;
    equipped.executor.release();
    wait_task_state(&hub, s.task_id, BridgeTaskState::Completed).await;
    wait_task_state(&hub, auto.task_id, BridgeTaskState::Completed).await;
    assert_eq!(
        hub.hub
            .task(s.task_id)
            .await
            .unwrap()
            .unwrap()
            .fencing_token,
        2
    );
    assert_eq!(
        hub.hub
            .task(auto.task_id)
            .await
            .unwrap()
            .unwrap()
            .completed_by,
        Some(equipped.id())
    );
}

#[tokio::test]
async fn a_node_that_reconnects_before_expiry_continues_and_its_result_counts() {
    let hub = TestHub::new().await;
    let node = TestNode::new("n", &hub.clock).await;
    pair_fully(&hub, &node).await;
    let s = spec();
    hub.hub.submit_task(s.clone()).await.unwrap();
    node.executor.wait_started(1).await;
    wait_lease_state(&hub, s.task_id, LeaseState::Active).await;

    disconnect(&hub, &node).await;
    hub.clock.advance(Duration::from_secs(40));
    hub.hub.tick().await.unwrap();
    // Unfinished work is preserved: still the same single live lease.
    assert_eq!(states(&hub, s.task_id).await, vec![LeaseState::Active]);
    assert_eq!(node.executor.cancelled.lock().len(), 0);
    let original_deadline = hub.hub.leases_for_task(s.task_id).await.unwrap()[0].expires_at;

    reconnect(&hub, &node).await;
    // The hub handles the node's reconcile on its reader task, after the
    // handshake has returned. Wait for it before moving the clock: a reconcile
    // that arrives after the deadline rightly cannot renew the lease.
    let h = hub.hub.clone();
    eventually("reconcile renewed the lease", || async {
        h.leases_for_task(s.task_id).await.unwrap()[0].expires_at > original_deadline
    })
    .await;
    // Reconciliation renewed the lease: it now survives past the original deadline.
    hub.clock.advance(Duration::from_secs(40));
    heartbeat(&node).await;
    hub.clock.advance(Duration::from_secs(25));
    hub.hub.tick().await.unwrap();
    assert_eq!(states(&hub, s.task_id).await, vec![LeaseState::Active]);
    assert_eq!(
        node.executor.started_count(),
        1,
        "the executor kept running; it was not started twice"
    );

    node.executor.release();
    wait_task_state(&hub, s.task_id, BridgeTaskState::Completed).await;
    let task = hub.hub.task(s.task_id).await.unwrap().unwrap();
    assert_eq!(
        (task.fencing_token, task.completed_by),
        (1, Some(node.id()))
    );
    assert_eq!(hub.hub.audit().count("lease_expired").await.unwrap(), 0);
}

#[tokio::test]
async fn a_node_that_returns_after_expiry_is_fenced_off_and_another_node_finishes() {
    let hub = TestHub::new().await;
    // Node A has its own clock, which will lag: A believes its lease is still good.
    let a = TestNode::new("a", &ManualClock::default()).await;
    let b = TestNode::new("b", &hub.clock).await;
    pair_fully(&hub, &a).await;
    let mut events = hub.events();

    let s = spec();
    hub.hub.submit_task(s.clone()).await.unwrap();
    a.executor.wait_started(1).await;
    wait_lease_state(&hub, s.task_id, LeaseState::Active).await;
    let old = hub.hub.live_lease(s.task_id).await.unwrap().unwrap();

    disconnect(&hub, &a).await;
    pair_fully(&hub, &b).await;
    // Not yet: the lease is still A's until ttl + grace have passed.
    hub.clock.advance(Duration::from_secs(69));
    // B is a live node: it keeps heartbeating while the clock moves on.
    heartbeat(&b).await;
    hub.hub.tick().await.unwrap();
    assert_eq!(states(&hub, s.task_id).await, vec![LeaseState::Active]);
    assert_eq!(b.executor.started_count(), 0);

    hub.clock.advance(Duration::from_secs(2));
    // B is a live node: it keeps heartbeating while the clock moves on.
    heartbeat(&b).await;
    hub.hub.tick().await.unwrap();
    next_event(&mut events, "expired", |e| {
        matches!(e, HubEvent::LeaseEnded { lease, state: LeaseState::Expired, .. } if *lease == old.lease_id).then_some(())
    })
    .await;
    b.executor.wait_started(1).await;
    wait_lease_state(&hub, s.task_id, LeaseState::Active).await;
    let new = hub.hub.live_lease(s.task_id).await.unwrap().unwrap();
    assert_eq!((new.device_id, new.fencing_token), (b.id(), 2));
    assert_eq!(b.executor.started.lock()[0].fencing_token, 2);
    assert_single_live_lease(&hub, s.task_id).await;

    // A finishes its stale work offline, then comes back with the result.
    let mut a_events = a.node.subscribe();
    a.executor.release();
    next_event(&mut a_events, "a finished", |e| {
        matches!(e, NodeEvent::TaskFinished { .. }).then_some(())
    })
    .await;
    assert!(a.node.held_leases().await.unwrap()[0].outcome.is_some());
    reconnect(&hub, &a).await;
    // The hub does not confirm the old lease; A drops it and its result.
    let reason = next_event(&mut a_events, "a dropped", |e| match e {
        NodeEvent::LeaseDropped { lease, reason } if *lease == old.lease_id => Some(reason.clone()),
        _ => None,
    })
    .await;
    assert_eq!(reason, "not confirmed by the hub");
    wait_held(&a, 0).await;
    assert_eq!(
        hub.hub.task(s.task_id).await.unwrap().unwrap().state,
        BridgeTaskState::Leased
    );
    assert_single_live_lease(&hub, s.task_id).await;

    // Only B's result is accepted. (B's executor shares the released gate of
    // its own instance, so release it now.)
    b.executor.release();
    wait_task_state(&hub, s.task_id, BridgeTaskState::Completed).await;
    let task = hub.hub.task(s.task_id).await.unwrap().unwrap();
    assert_eq!(task.completed_by, Some(b.id()));
    assert_eq!(
        task.outcome.unwrap().payload,
        json!({ "by": "b", "token": 2, "resumed": false })
    );
    assert_eq!(
        states(&hub, s.task_id).await,
        vec![LeaseState::Expired, LeaseState::Completed]
    );
    wait_audit(hub.hub.audit(), "lease_expired", 1).await;
    wait_audit(hub.hub.audit(), "lease_rejected", 1).await;
    wait_audit(hub.hub.audit(), "lease_result_accepted", 1).await;
}

#[tokio::test]
async fn a_late_or_forged_result_is_rejected_on_the_wire_and_the_sender_is_told_to_stop() {
    let hub = TestHub::new().await;
    let a = TestNode::new("a", &hub.clock).await;
    let b = TestNode::new("b", &hub.clock).await;
    pair_fully(&hub, &a).await;
    disconnect(&hub, &a).await;
    // From here on "A" is played by a raw peer that ignores every rule.
    let mut rogue = raw_paired_session(&hub, &a.identity).await;
    rogue.send(Message::Reconcile { held: vec![] }).await;
    let mut events = hub.events();

    let s = spec();
    hub.hub.submit_task(s.clone()).await.unwrap();
    let offer: LeaseOffer = rogue
        .recv_until("offer", |m| match m {
            Message::LeaseOffer(o) => Some(o.clone()),
            _ => None,
        })
        .await;
    assert_eq!(
        offer.ttl_ms,
        Some(60_000),
        "the node is told the bare TTL, not the hub's grace"
    );
    rogue
        .send(Message::LeaseAccept {
            lease_id: offer.lease_id,
        })
        .await;
    wait_lease_state(&hub, s.task_id, LeaseState::Active).await;

    // The rogue goes quiet (but stays connected); the lease expires and moves to B.
    pair_fully(&hub, &b).await;
    hub.clock.advance(Duration::from_secs(71));
    // B is a live node: it keeps heartbeating while the clock moves on.
    heartbeat(&b).await;
    // Keep the rogue's session alive so only the lease, not the session, timed out.
    rogue
        .send(Message::Heartbeat {
            seq: 1,
            leases: vec![],
        })
        .await;
    rogue
        .recv_until("heartbeat ack", |m| {
            matches!(m, Message::HeartbeatAck { seq: 1, .. }).then_some(())
        })
        .await;
    hub.hub.tick().await.unwrap();
    let stop = rogue
        .recv_until("revoke", |m| match m {
            Message::LeaseRevoke { lease_id, reason } => Some((*lease_id, *reason)),
            _ => None,
        })
        .await;
    assert_eq!(
        stop,
        (offer.lease_id, RevokeReason::Expired),
        "the old holder is told to stop"
    );
    b.executor.wait_started(1).await;
    wait_lease_state(&hub, s.task_id, LeaseState::Active).await;
    let current = hub.hub.live_lease(s.task_id).await.unwrap().unwrap();
    assert_eq!(current.fencing_token, 2);

    let outcome = TaskOutcome::completed(json!({ "by": "rogue" }));
    let attempts = [
        // The honest-but-late result.
        (offer.lease_id, 1u64),
        // The old lease with the new token.
        (offer.lease_id, 2),
        // B's lease id, stolen, with either token.
        (current.lease_id, 2),
        (current.lease_id, 1),
        // A lease that never existed.
        (LeaseId::new(), 2),
    ];
    for (lease_id, token) in attempts {
        rogue
            .send(Message::TaskResult {
                lease_id,
                task_id: s.task_id,
                fencing_token: token,
                outcome: outcome.clone(),
            })
            .await;
        let (acked, accepted) = rogue
            .recv_until("result ack", |m| match m {
                Message::ResultAck {
                    lease_id, accepted, ..
                } => Some((*lease_id, *accepted)),
                _ => None,
            })
            .await;
        assert_eq!(
            (acked, accepted),
            (lease_id, false),
            "lease {lease_id} token {token} must be rejected"
        );
    }
    next_event(&mut events, "rejected", |e| {
        matches!(e, HubEvent::ResultRejected { device, .. } if *device == a.id()).then_some(())
    })
    .await;
    // Stale progress is not recorded either, and draws another stop order.
    rogue
        .send(Message::TaskEvent {
            lease_id: offer.lease_id,
            fencing_token: 1,
            seq: 0,
            update: TaskUpdate::Status {
                state: "ALMOST".into(),
            },
        })
        .await;
    rogue
        .recv_until("second revoke", |m| {
            matches!(
                m,
                Message::LeaseRevoke {
                    reason: RevokeReason::Superseded,
                    ..
                }
            )
            .then_some(())
        })
        .await;
    // A stale holder cannot renew, accept again, release or decline B's lease.
    rogue
        .send(Message::Heartbeat {
            seq: 2,
            leases: vec![offer.lease_id, current.lease_id],
        })
        .await;
    let (renewed, revoked) = rogue
        .recv_until("heartbeat ack", |m| match m {
            Message::HeartbeatAck {
                seq: 2,
                renewed,
                revoked,
            } => Some((renewed.clone(), revoked.clone())),
            _ => None,
        })
        .await;
    assert!(renewed.is_empty());
    assert_eq!(revoked.len(), 2);
    rogue
        .send(Message::LeaseRelease {
            lease_id: current.lease_id,
            reason: "mine".into(),
        })
        .await;
    rogue
        .send(Message::LeaseDecline {
            lease_id: current.lease_id,
            reason: "mine".into(),
        })
        .await;
    rogue
        .send(Message::LeaseAccept {
            lease_id: current.lease_id,
        })
        .await;
    rogue
        .recv_until("accept refused", |m| {
            matches!(m, Message::LeaseRevoke { lease_id, .. } if *lease_id == current.lease_id)
                .then_some(())
        })
        .await;

    let h = hub.hub.clone();
    eventually("b's status recorded", || async {
        h.live_lease(s.task_id)
            .await
            .unwrap()
            .is_some_and(|l| l.status.is_some())
    })
    .await;
    let live = hub.hub.live_lease(s.task_id).await.unwrap().unwrap();
    assert_eq!(
        (live.lease_id, live.device_id, live.status.as_deref()),
        (current.lease_id, b.id(), Some("WORKING"))
    );
    assert_eq!(
        hub.hub.task(s.task_id).await.unwrap().unwrap().state,
        BridgeTaskState::Leased
    );

    b.executor.release();
    wait_task_state(&hub, s.task_id, BridgeTaskState::Completed).await;
    let task = hub.hub.task(s.task_id).await.unwrap().unwrap();
    assert_eq!(task.outcome.unwrap().payload["by"], "b");
    wait_audit(hub.hub.audit(), "lease_result_accepted", 1).await;
    assert!(hub.hub.audit().count("lease_rejected").await.unwrap() >= 5);
}

#[tokio::test]
async fn delivering_the_same_result_twice_is_idempotent() {
    let hub = TestHub::new().await;
    let a = TestNode::new("a", &hub.clock).await;
    pair_fully(&hub, &a).await;
    disconnect(&hub, &a).await;
    let mut peer = raw_paired_session(&hub, &a.identity).await;
    peer.send(Message::Reconcile { held: vec![] }).await;
    let mut events = hub.events();

    let s = spec();
    hub.hub.submit_task(s.clone()).await.unwrap();
    let offer = peer
        .recv_until("offer", |m| match m {
            Message::LeaseOffer(o) => Some(o.clone()),
            _ => None,
        })
        .await;
    peer.send(Message::LeaseAccept {
        lease_id: offer.lease_id,
    })
    .await;
    let result = Message::TaskResult {
        lease_id: offer.lease_id,
        task_id: s.task_id,
        fencing_token: offer.fencing_token,
        outcome: TaskOutcome::completed(json!({ "n": 1 })),
    };
    for _ in 0..3 {
        peer.send(result.clone()).await;
        let accepted = peer
            .recv_until("ack", |m| match m {
                Message::ResultAck { accepted, .. } => Some(*accepted),
                _ => None,
            })
            .await;
        assert!(accepted, "a repeated delivery is acknowledged again");
    }
    // A different payload under the same, already finished lease changes nothing.
    peer.send(Message::TaskResult {
        lease_id: offer.lease_id,
        task_id: s.task_id,
        fencing_token: offer.fencing_token,
        outcome: TaskOutcome::completed(json!({ "n": 999 })),
    })
    .await;
    peer.recv_until("ack", |m| {
        matches!(m, Message::ResultAck { .. }).then_some(())
    })
    .await;

    let task = hub.hub.task(s.task_id).await.unwrap().unwrap();
    assert_eq!(task.outcome.unwrap().payload, json!({ "n": 1 }));
    wait_audit(hub.hub.audit(), "lease_result_accepted", 1).await;
    next_event(&mut events, "finished", |e| {
        matches!(e, HubEvent::TaskFinished { .. }).then_some(())
    })
    .await;
    let mut finished_again = 0;
    while let Ok(event) = events.try_recv() {
        if matches!(event, HubEvent::TaskFinished { .. }) {
            finished_again += 1;
        }
    }
    assert_eq!(
        finished_again, 0,
        "the application hears about a finished task exactly once"
    );
}

#[tokio::test]
async fn leases_survive_a_hub_restart() {
    let mut hub = TestHub::new().await;
    let node = TestNode::new("n", &hub.clock).await;
    pair_fully(&hub, &node).await;
    let s = spec();
    hub.hub.submit_task(s.clone()).await.unwrap();
    node.executor.wait_started(1).await;
    wait_lease_state(&hub, s.task_id, LeaseState::Active).await;
    let before = hub.hub.live_lease(s.task_id).await.unwrap().unwrap();

    hub.restart().await;
    let n = node.node.clone();
    eventually("node sees the hub go away", || async { !n.is_connected() }).await;
    assert!(
        !hub.hub.is_online(node.id()),
        "a fresh hub process has no sessions"
    );
    assert!(!hub.hub.device(node.id()).await.unwrap().unwrap().online);
    // The new process knows the lease and does not hand the task out again.
    hub.hub.tick().await.unwrap();
    assert_eq!(states(&hub, s.task_id).await, vec![LeaseState::Active]);

    reconnect(&hub, &node).await;
    heartbeat(&node).await;
    let after = hub.hub.live_lease(s.task_id).await.unwrap().unwrap();
    assert_eq!((after.lease_id, after.fencing_token), (before.lease_id, 1));
    assert_eq!(node.executor.started_count(), 1);

    node.executor.release();
    wait_task_state(&hub, s.task_id, BridgeTaskState::Completed).await;
    assert_eq!(
        hub.hub
            .task(s.task_id)
            .await
            .unwrap()
            .unwrap()
            .fencing_token,
        1
    );
}

#[tokio::test]
async fn leases_survive_a_node_restart_and_the_executor_is_resumed() {
    let hub = TestHub::new().await;
    let mut node = TestNode::new("n", &hub.clock).await;
    pair_fully(&hub, &node).await;
    let s = spec();
    hub.hub.submit_task(s.clone()).await.unwrap();
    node.executor.wait_started(1).await;
    wait_lease_state(&hub, s.task_id, LeaseState::Active).await;

    // The process dies mid-task. The new one finds the lease in its database
    // and, since it is still valid by its own clock, resumes at once.
    node.restart().await;
    node.executor.wait_started(1).await;
    let resumed = node.executor.started.lock()[0].clone();
    assert!(resumed.resumed);
    assert_eq!((resumed.task_id, resumed.fencing_token), (s.task_id, 1));
    let (h, id) = (hub.hub.clone(), node.id());
    eventually("hub sees the old session end", || async {
        !h.is_online(id)
    })
    .await;

    reconnect(&hub, &node).await;
    heartbeat(&node).await;
    assert_eq!(
        node.executor.started_count(),
        1,
        "reconciliation must not start it a second time"
    );
    node.executor.release();
    wait_task_state(&hub, s.task_id, BridgeTaskState::Completed).await;
    let task = hub.hub.task(s.task_id).await.unwrap().unwrap();
    assert_eq!(
        task.outcome.unwrap().payload,
        json!({ "by": "n", "token": 1, "resumed": true })
    );
    assert_eq!(states(&hub, s.task_id).await, vec![LeaseState::Completed]);
}

#[tokio::test]
async fn a_result_finished_offline_survives_a_node_restart_and_is_delivered_once() {
    let hub = TestHub::new().await;
    let mut node = TestNode::new("n", &hub.clock).await;
    pair_fully(&hub, &node).await;
    let s = spec();
    hub.hub.submit_task(s.clone()).await.unwrap();
    node.executor.wait_started(1).await;
    wait_lease_state(&hub, s.task_id, LeaseState::Active).await;

    disconnect(&hub, &node).await;
    let mut node_events = node.node.subscribe();
    node.executor.release();
    next_event(&mut node_events, "finished", |e| {
        matches!(e, NodeEvent::TaskFinished { .. }).then_some(())
    })
    .await;

    node.restart().await;
    let held = node.node.held_leases().await.unwrap();
    assert_eq!(held.len(), 1);
    assert!(
        held[0].outcome.is_some(),
        "the unacknowledged result is on disk"
    );
    assert_eq!(
        node.executor.started_count(),
        0,
        "finished work is not redone"
    );

    reconnect(&hub, &node).await;
    wait_task_state(&hub, s.task_id, BridgeTaskState::Completed).await;
    wait_held(&node, 0).await;
    assert_eq!(node.executor.started_count(), 0);
    assert_eq!(
        hub.hub
            .task(s.task_id)
            .await
            .unwrap()
            .unwrap()
            .outcome
            .unwrap()
            .payload["resumed"],
        false
    );
}

#[tokio::test]
async fn a_restarted_node_whose_lease_expired_meanwhile_does_not_resume() {
    let hub = TestHub::new().await;
    let mut node = TestNode::new("n", &hub.clock).await;
    pair_fully(&hub, &node).await;
    let s = TaskSpec {
        auto_assign: false,
        ..spec()
    };
    hub.hub.submit_task(s.clone()).await.unwrap();
    hub.hub.assign_task(s.task_id, node.id()).await.unwrap();
    node.executor.wait_started(1).await;
    wait_lease_state(&hub, s.task_id, LeaseState::Active).await;

    // The machine is off for longer than the lease.
    node.node.disconnect().await;
    hub.clock.advance(Duration::from_secs(300));
    node.restart().await;
    assert_eq!(
        node.executor.started_count(),
        0,
        "an expired lease is not resumed on start-up"
    );
    node.node.tick().await.unwrap();
    wait_held(&node, 0).await;
    wait_audit(node.node.audit(), "lease_dropped", 1).await;

    hub.hub.tick().await.unwrap();
    assert_eq!(states(&hub, s.task_id).await, vec![LeaseState::Expired]);
    assert_eq!(
        hub.hub.task(s.task_id).await.unwrap().unwrap().state,
        BridgeTaskState::Pending
    );
}

#[tokio::test]
async fn a_cut_off_node_stops_by_itself_before_the_hub_reassigns() {
    let hub = TestHub::new().await;
    let node = TestNode::new("n", &hub.clock).await;
    pair_fully(&hub, &node).await;
    let s = spec();
    hub.hub.submit_task(s.clone()).await.unwrap();
    node.executor.wait_started(1).await;
    wait_lease_state(&hub, s.task_id, LeaseState::Active).await;
    disconnect(&hub, &node).await;

    // 61 s: past the node's own deadline (ttl), not yet past the hub's (ttl + grace).
    hub.clock.advance(Duration::from_secs(61));
    hub.hub.tick().await.unwrap();
    assert_eq!(states(&hub, s.task_id).await, vec![LeaseState::Active]);
    node.node.tick().await.unwrap();
    node.executor.wait_cancelled(1).await;
    wait_held(&node, 0).await;
    // Even if the executor ignores the cancellation and returns a result, it is discarded.
    node.executor.release();
    tokio::time::sleep(Duration::from_millis(20)).await;
    assert!(node.node.held_leases().await.unwrap().is_empty());

    hub.clock.advance(Duration::from_secs(10));
    hub.hub.tick().await.unwrap();
    assert_eq!(states(&hub, s.task_id).await, vec![LeaseState::Expired]);
}

#[tokio::test]
async fn policy_wait_keeps_the_task_with_its_node_until_the_operator_reassigns() {
    let hub = TestHub::new().await;
    let a = TestNode::new("a", &hub.clock).await;
    let b = TestNode::new("b", &hub.clock).await;
    pair_fully(&hub, &a).await;
    let s = TaskSpec {
        policy: DisconnectPolicy::Wait,
        ..spec()
    };
    hub.hub.submit_task(s.clone()).await.unwrap();
    a.executor.wait_started(1).await;
    wait_lease_state(&hub, s.task_id, LeaseState::Active).await;
    assert_eq!(a.node.held_leases().await.unwrap()[0].ttl_ms, None);

    disconnect(&hub, &a).await;
    pair_fully(&hub, &b).await;
    hub.clock.advance(Duration::from_secs(7 * 86_400));
    // B is a live node: it keeps heartbeating while the clock moves on.
    heartbeat(&b).await;
    hub.hub.tick().await.unwrap();
    a.node.tick().await.unwrap();
    // A week later: still A's, B was never asked, A is still working.
    assert_eq!(states(&hub, s.task_id).await, vec![LeaseState::Active]);
    assert_eq!(b.executor.started_count(), 0);
    assert_eq!(a.executor.cancelled.lock().len(), 0);
    assert_eq!(a.node.held_leases().await.unwrap().len(), 1);

    // The operator decides A is not coming back.
    hub.hub.reassign_task(s.task_id).await.unwrap();
    b.executor.wait_started(1).await;
    assert_eq!(b.executor.started.lock()[0].fencing_token, 2);
    assert_single_live_lease(&hub, s.task_id).await;

    // A does come back after all - and is told its lease is gone.
    reconnect(&hub, &a).await;
    a.executor.wait_cancelled(1).await;
    wait_held(&a, 0).await;
    b.executor.release();
    wait_task_state(&hub, s.task_id, BridgeTaskState::Completed).await;
    assert_eq!(
        hub.hub.task(s.task_id).await.unwrap().unwrap().completed_by,
        Some(b.id())
    );
    assert_eq!(
        states(&hub, s.task_id).await,
        vec![LeaseState::Revoked, LeaseState::Completed]
    );
}

#[tokio::test]
async fn cancelling_a_task_stops_the_node_and_discards_its_result() {
    let hub = TestHub::new().await;
    let node = TestNode::new("n", &hub.clock).await;
    pair_fully(&hub, &node).await;
    let mut events = hub.events();
    let s = spec();
    hub.hub.submit_task(s.clone()).await.unwrap();
    node.executor.wait_started(1).await;
    wait_lease_state(&hub, s.task_id, LeaseState::Active).await;

    hub.hub.cancel_task(s.task_id).await.unwrap();
    next_event(&mut events, "cancelled", |e| {
        matches!(e, HubEvent::TaskCancelled { .. }).then_some(())
    })
    .await;
    node.executor.wait_cancelled(1).await;
    wait_held(&node, 0).await;
    assert_eq!(
        hub.hub.task(s.task_id).await.unwrap().unwrap().state,
        BridgeTaskState::Cancelled
    );
    assert_eq!(states(&hub, s.task_id).await, vec![LeaseState::Canceled]);
    assert!(matches!(
        hub.hub.cancel_task(s.task_id).await,
        Err(BridgeError::Conflict(_))
    ));
    // Nothing is offered again on later ticks.
    hub.hub.tick().await.unwrap();
    assert_eq!(states(&hub, s.task_id).await.len(), 1);

    // Re-queueing makes it runnable again with a higher token.
    assert!(hub.hub.requeue_task(s.task_id).await.unwrap());
    node.executor.wait_started(2).await;
    assert_eq!(node.executor.started.lock()[1].fencing_token, 2);
}

#[tokio::test]
async fn revoking_a_device_or_its_grant_takes_its_leases_back() {
    let hub = TestHub::new().await;
    let a = TestNode::new("a", &hub.clock).await;
    let b = TestNode::new("b", &hub.clock).await;
    pair_fully(&hub, &a).await;
    let first = spec();
    let second = spec();
    hub.hub.submit_task(first.clone()).await.unwrap();
    hub.hub.submit_task(second.clone()).await.unwrap();
    a.executor.wait_started(2).await;
    wait_lease_state(&hub, second.task_id, LeaseState::Active).await;
    pair_fully(&hub, &b).await;

    // Removing the grant: leases come back and move to B.
    hub.hub
        .set_grants(a.id(), GrantSet::default())
        .await
        .unwrap();
    a.executor.wait_cancelled(2).await;
    wait_held(&a, 0).await;
    b.executor.wait_started(2).await;
    for task in [first.task_id, second.task_id] {
        assert_single_live_lease(&hub, task).await;
        assert_eq!(
            hub.hub.live_lease(task).await.unwrap().unwrap().device_id,
            b.id()
        );
    }
    assert!(matches!(
        hub.hub.assign_task(first.task_id, a.id()).await,
        Err(BridgeError::NotGranted(_))
    ));

    // Revoking B outright: its leases are revoked, the tasks wait for a node.
    hub.hub.revoke_device(b.id()).await.unwrap();
    b.executor.wait_cancelled(2).await;
    for task in [first.task_id, second.task_id] {
        assert_eq!(
            hub.hub.task(task).await.unwrap().unwrap().state,
            BridgeTaskState::Pending
        );
        assert!(hub.hub.live_lease(task).await.unwrap().is_none());
    }
    wait_audit(hub.hub.audit(), "lease_revoked", 4).await;

    // Give A its grant back: the pending work resumes there, tokens keep growing.
    hub.hub.set_grants(a.id(), full_grants()).await.unwrap();
    hub.hub.tick().await.unwrap();
    a.executor.wait_started(4).await;
    assert_eq!(
        hub.hub
            .live_lease(first.task_id)
            .await
            .unwrap()
            .unwrap()
            .fencing_token,
        3
    );
}

tokio::task_local! {
    /// Set around the one call whose clock read [`TrapClock`] may hold up.
    static TRAPPED: ();
}

/// A hub clock that, inside [`TRAPPED`], holds up one read: the one after
/// `skip` others. Lets a test stop an offer between its checks and the lease
/// it writes, where `offer` reads the time.
struct TrapClock {
    clock: ManualClock,
    skip: std::sync::atomic::AtomicUsize,
    trapped: parking_lot::Mutex<Option<tokio::sync::oneshot::Sender<()>>>,
    release: parking_lot::Mutex<Option<std::sync::mpsc::Receiver<()>>>,
}

impl aai_bridge::clock::Clock for TrapClock {
    fn now(&self) -> chrono::DateTime<chrono::Utc> {
        if TRAPPED.try_with(|_| ()).is_ok()
            && self.skip.fetch_sub(1, std::sync::atomic::Ordering::SeqCst) == 0
        {
            if let Some(trapped) = self.trapped.lock().take() {
                let _ = trapped.send(());
            }
            // Blocks this worker thread; the test runs on the others.
            if let Some(release) = self.release.lock().take() {
                let _ = release.recv_timeout(Duration::from_secs(30));
            }
        }
        self.clock.now()
    }
}

/// An offer that passed its checks just before the device was revoked must
/// not leave a lease behind: a revoked device never holds work.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_offer_already_past_its_checks_cannot_outlive_a_revocation() {
    let (trapped_tx, trapped_rx) = tokio::sync::oneshot::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    let clock = ManualClock::default();
    let trap = std::sync::Arc::new(TrapClock {
        clock: clock.clone(),
        // `offer` reads the time first right after its checks.
        skip: std::sync::atomic::AtomicUsize::new(0),
        trapped: parking_lot::Mutex::new(Some(trapped_tx)),
        release: parking_lot::Mutex::new(Some(release_rx)),
    });
    let hub = TestHub::with_hub_clock(clock, trap).await;
    let b = TestNode::new("b", &hub.clock).await;
    pair_fully(&hub, &b).await;

    // Assigned by hand, so no dispatch of the hub's own offers it meanwhile.
    let task = TaskSpec {
        auto_assign: false,
        ..spec()
    };
    hub.hub.submit_task(task.clone()).await.unwrap();

    // The offer to B is past its checks and about to write the lease.
    let assigning = {
        let (h, t, id) = (hub.hub.clone(), task.task_id, b.id());
        tokio::spawn(TRAPPED.scope((), async move { h.assign_task(t, id).await }))
    };
    tokio::time::timeout(Duration::from_secs(10), trapped_rx)
        .await
        .expect("the offer never got past its checks")
        .unwrap();

    let mut revoking = {
        let (h, id) = (hub.hub.clone(), b.id());
        tokio::spawn(async move { h.revoke_device(id).await })
    };
    // A revocation that does not wait for the offer gets the time to finish first.
    let early = tokio::time::timeout(Duration::from_millis(500), &mut revoking)
        .await
        .ok();
    release_tx.send(()).unwrap();
    assigning.await.unwrap().unwrap();
    match early {
        Some(done) => done,
        None => revoking.await,
    }
    .unwrap()
    .unwrap();

    assert_eq!(
        hub.hub.task(task.task_id).await.unwrap().unwrap().state,
        BridgeTaskState::Pending
    );
    assert!(hub.hub.live_lease(task.task_id).await.unwrap().is_none());
    for lease in hub.hub.leases_for_task(task.task_id).await.unwrap() {
        assert_eq!(lease.device_id, b.id());
        assert_eq!(lease.state, LeaseState::Revoked);
    }
}

#[tokio::test]
async fn reconciliation_repairs_lost_offers_and_lost_leases() {
    let hub = TestHub::new().await;
    let node = TestNode::new("n", &hub.clock).await;
    pair_fully(&hub, &node).await;
    disconnect(&hub, &node).await;

    // 1. The offer is sent to a session that dies before answering.
    let mut flaky = raw_paired_session(&hub, &node.identity).await;
    flaky.send(Message::Reconcile { held: vec![] }).await;
    let s = spec();
    hub.hub.submit_task(s.clone()).await.unwrap();
    let offer = flaky
        .recv_until("offer", |m| match m {
            Message::LeaseOffer(o) => Some(o.clone()),
            _ => None,
        })
        .await;
    flaky.close().await;
    let (h, id) = (hub.hub.clone(), node.id());
    eventually("offline", || async { !h.is_online(id) }).await;
    assert_eq!(states(&hub, s.task_id).await, vec![LeaseState::Offered]);

    // The real node connects holding nothing; the hub repeats the same offer.
    reconnect(&hub, &node).await;
    node.executor.wait_started(1).await;
    wait_lease_state(&hub, s.task_id, LeaseState::Active).await;
    let started = node.executor.started.lock()[0].clone();
    assert_eq!(
        (started.lease_id, started.fencing_token),
        (offer.lease_id, 1),
        "same lease, no new token"
    );

    // 2. The accept got lost: the node holds a lease the hub only has as offered.
    disconnect(&hub, &node).await;
    let t = spec();
    let mut half = raw_paired_session(&hub, &node.identity).await;
    half.send(Message::Reconcile {
        held: vec![HeldLeaseInfo {
            lease_id: offer.lease_id,
            task_id: s.task_id,
            fencing_token: 1,
        }],
    })
    .await;
    hub.hub.submit_task(t.clone()).await.unwrap();
    let second = half
        .recv_until("offer", |m| match m {
            Message::LeaseOffer(o) if o.task_id == t.task_id => Some(o.clone()),
            _ => None,
        })
        .await;
    // Reporting it as held counts as accepting it.
    half.send(Message::Reconcile {
        held: vec![
            HeldLeaseInfo {
                lease_id: offer.lease_id,
                task_id: s.task_id,
                fencing_token: 1,
            },
            HeldLeaseInfo {
                lease_id: second.lease_id,
                task_id: t.task_id,
                fencing_token: 1,
            },
        ],
    })
    .await;
    let confirmed = half
        .recv_until("reconcile ack", |m| match m {
            Message::ReconcileAck { confirmed, revoked }
                if revoked.is_empty() && confirmed.len() == 2 =>
            {
                Some(confirmed.clone())
            }
            _ => None,
        })
        .await;
    assert!(confirmed.contains(&second.lease_id));
    assert_eq!(states(&hub, t.task_id).await, vec![LeaseState::Active]);

    // 3. The node lost its state: it reports nothing, although the hub has
    //    two active leases for it. They are released, not left dangling.
    half.send(Message::Reconcile { held: vec![] }).await;
    half.recv_until("empty ack", |m| {
        matches!(m, Message::ReconcileAck { confirmed, .. } if confirmed.is_empty()).then_some(())
    })
    .await;
    wait_lease_state(&hub, s.task_id, LeaseState::Offered).await;
    let history = states(&hub, s.task_id).await;
    assert_eq!(
        history,
        vec![LeaseState::Released, LeaseState::Offered],
        "released, then offered afresh with a new token"
    );
    assert_single_live_lease(&hub, t.task_id).await;
    assert_eq!(
        hub.hub
            .live_lease(s.task_id)
            .await
            .unwrap()
            .unwrap()
            .fencing_token,
        2
    );

    // 4. Claims about leases the hub never issued, or with a wrong token, are revoked.
    half.send(Message::Reconcile {
        held: vec![
            HeldLeaseInfo {
                lease_id: LeaseId::new(),
                task_id: s.task_id,
                fencing_token: 2,
            },
            HeldLeaseInfo {
                lease_id: offer.lease_id,
                task_id: s.task_id,
                fencing_token: 2,
            },
        ],
    })
    .await;
    half.recv_until("revoking ack", |m| matches!(m, Message::ReconcileAck { confirmed, revoked } if confirmed.is_empty() && revoked.len() == 2).then_some(()))
        .await;
}

#[tokio::test]
async fn a_crashing_executor_reports_failure_and_capacity_is_respected() {
    let hub = TestHub::new().await;
    let node = TestNode::new("n", &hub.clock).await;
    pair_fully(&hub, &node).await;

    *node.executor.panic_on_run.lock() = true;
    let crash = spec();
    hub.hub.submit_task(crash.clone()).await.unwrap();
    wait_task_state(&hub, crash.task_id, BridgeTaskState::Failed).await;
    let outcome = hub
        .hub
        .task(crash.task_id)
        .await
        .unwrap()
        .unwrap()
        .outcome
        .unwrap();
    assert_eq!(outcome.status, TaskOutcomeStatus::Failed);
    assert!(outcome.error.unwrap().contains("executor crashed"));
    *node.executor.panic_on_run.lock() = false;

    // Four tasks fill the node (default capacity); the fifth is declined as busy.
    let tasks: Vec<TaskSpec> = (0..5)
        .map(|_| TaskSpec {
            auto_assign: false,
            ..spec()
        })
        .collect();
    for t in &tasks[..4] {
        hub.hub.submit_task(t.clone()).await.unwrap();
        hub.hub.assign_task(t.task_id, node.id()).await.unwrap();
    }
    node.executor.wait_started(5).await;
    hub.hub.submit_task(tasks[4].clone()).await.unwrap();
    hub.hub
        .assign_task(tasks[4].task_id, node.id())
        .await
        .unwrap();
    wait_lease_state(&hub, tasks[4].task_id, LeaseState::Declined).await;
    let declined = hub.hub.leases_for_task(tasks[4].task_id).await.unwrap();
    assert_eq!(
        declined[0].end_reason.as_deref(),
        Some("busy: task capacity reached")
    );
    node.executor.release();
    for t in &tasks[..4] {
        wait_task_state(&hub, t.task_id, BridgeTaskState::Completed).await;
    }
}

#[tokio::test]
async fn many_tasks_and_two_nodes_never_overlap() {
    let hub = TestHub::new().await;
    let a = TestNode::new("a", &hub.clock).await;
    let b = TestNode::new("b", &hub.clock).await;
    pair_fully(&hub, &a).await;
    pair_fully(&hub, &b).await;
    a.executor.release();
    b.executor.release();

    let tasks: Vec<TaskSpec> = (0..12).map(|_| spec()).collect();
    for (i, t) in tasks.iter().enumerate() {
        hub.hub.submit_task(t.clone()).await.unwrap();
        // Churn while work is in flight: disconnects, expiries, reconnects.
        match i % 4 {
            1 => {
                disconnect(&hub, &a).await;
                hub.clock.advance(Duration::from_secs(80));
                // B stays in touch (and renews whatever it is working on).
                heartbeat(&b).await;
                hub.hub.tick().await.unwrap();
            }
            2 => reconnect(&hub, &a).await,
            _ => hub.hub.tick().await.unwrap(),
        }
        for t in &tasks[..=i] {
            assert_single_live_lease(&hub, t.task_id).await;
        }
    }
    for _ in 0..3 {
        hub.hub.tick().await.unwrap();
    }
    for t in &tasks {
        wait_task_state(&hub, t.task_id, BridgeTaskState::Completed).await;
        let leases = hub.hub.leases_for_task(t.task_id).await.unwrap();
        // Exactly one lease produced the accepted result, and it was the last one issued.
        assert_eq!(
            leases
                .iter()
                .filter(|l| l.state == LeaseState::Completed)
                .count(),
            1
        );
        assert_eq!(leases.last().unwrap().state, LeaseState::Completed);
        let tokens: Vec<u64> = leases.iter().map(|l| l.fencing_token).collect();
        assert!(
            tokens.windows(2).all(|w| w[0] < w[1]),
            "tokens must strictly increase: {tokens:?}"
        );
        let task = hub.hub.task(t.task_id).await.unwrap().unwrap();
        assert_eq!(
            task.outcome.unwrap().payload["token"],
            *tokens.last().unwrap()
        );
    }
    wait_audit(hub.hub.audit(), "lease_result_accepted", 12).await;
}

#[tokio::test]
async fn a_device_revoked_while_offline_drops_its_leases_when_the_hub_turns_it_away() {
    let hub = TestHub::new().await;
    let node = TestNode::new("n", &hub.clock).await;
    pair_fully(&hub, &node).await;
    // Policy `wait`: no deadline, so nothing but the hub's word ends this lease.
    let s = TaskSpec {
        policy: DisconnectPolicy::Wait,
        ..spec()
    };
    hub.hub.submit_task(s.clone()).await.unwrap();
    node.executor.wait_started(1).await;
    wait_lease_state(&hub, s.task_id, LeaseState::Active).await;

    disconnect(&hub, &node).await;
    hub.hub.revoke_device(node.id()).await.unwrap();
    assert_eq!(node.executor.cancelled.lock().len(), 0);

    let (accepted, connected) = connect(&hub, &node).await;
    assert!(matches!(accepted, Err(BridgeError::Revoked)));
    assert!(matches!(connected, Err(BridgeError::Revoked)));
    node.executor.wait_cancelled(1).await;
    wait_held(&node, 0).await;
    assert_eq!(states(&hub, s.task_id).await, vec![LeaseState::Revoked]);
}
