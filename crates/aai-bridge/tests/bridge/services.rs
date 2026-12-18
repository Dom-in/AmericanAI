//! Grants, remote inference, resource reporting, file transfer and logs.

use crate::common::*;
use aai_bridge::files::PARTIAL_DIR;
use aai_bridge::grants::{Capability, FileGrant, GrantSet};
use aai_bridge::hub::HubEvent;
use aai_bridge::lease::{BridgeTaskState, TaskSpec};
use aai_bridge::node::NodeEvent;
use aai_bridge::protocol::{FILE_CHUNK_BYTES, Message, Requirements};
use aai_bridge::{BridgeError, InferenceEvent};
use aai_core::EventKind;
use aai_core::id::TaskId;
use data_encoding::HEXLOWER;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::time::Duration;
use uuid::Uuid;

fn sha(data: &[u8]) -> String {
    HEXLOWER.encode(&Sha256::digest(data))
}

fn bytes(n: usize) -> Vec<u8> {
    (0..n).map(|i| (i * 31 % 251) as u8).collect()
}

async fn refusals(audit: &aai_bridge::audit::AuditLog) -> Vec<(String, String)> {
    audit
        .list(Some("request_refused"), 100)
        .await
        .unwrap()
        .into_iter()
        .map(|e| {
            (
                e.detail["request"].as_str().unwrap().to_string(),
                e.detail["capability"].as_str().unwrap().to_string(),
            )
        })
        .collect()
}

#[tokio::test]
async fn every_request_type_is_refused_by_the_receiver_without_its_grant_and_audited() {
    let hub = TestHub::new().await;
    let node = TestNode::new("n", &hub.clock).await;
    // The hub is willing to use the node for everything; the node grants nothing.
    pair(&hub, &node, full_grants(), GrantSet::none()).await;
    let mut node_events = node.node.subscribe();

    // Inference: refused by the node, the model is never invoked.
    let stream = hub
        .hub
        .infer(node.id(), "local-llm", json!({ "prompt": "hi" }))
        .await
        .unwrap();
    assert!(is_refused(&stream.collect().await.unwrap_err()));
    assert!(node.backend.served.lock().is_empty());

    // Tasks: the offer is declined as refused, the executor never sees it.
    let s = TaskSpec {
        auto_assign: false,
        ..TaskSpec::new(TaskId::new(), json!({}))
    };
    hub.hub.submit_task(s.clone()).await.unwrap();
    hub.hub.assign_task(s.task_id, node.id()).await.unwrap();
    let h = hub.hub.clone();
    eventually("offer declined", || async {
        h.task(s.task_id).await.unwrap().unwrap().state == BridgeTaskState::Pending
    })
    .await;
    let lease = &hub.hub.leases_for_task(s.task_id).await.unwrap()[0];
    assert_eq!(
        lease.end_reason.as_deref(),
        Some("refused: capability run_tasks is not granted")
    );
    assert_eq!(node.executor.started_count(), 0);

    // Files: nothing is written anywhere.
    let source = hub.dir.path().join("payload.bin");
    std::fs::write(&source, b"data").unwrap();
    assert!(is_refused(
        &hub.hub
            .send_file(node.id(), &source, "payload.bin", false)
            .await
            .unwrap_err()
    ));
    assert!(std::fs::read_dir(node.inbox()).unwrap().next().is_none());

    // Logs.
    assert!(is_refused(
        &hub.hub.fetch_logs(node.id(), 10).await.unwrap_err()
    ));

    let mut seen = refusals(node.node.audit()).await;
    seen.sort();
    assert_eq!(
        seen,
        vec![
            ("file_offer".to_string(), "file_transfer".to_string()),
            (
                "inference_request".to_string(),
                "serve_inference".to_string()
            ),
            ("lease_offer".to_string(), "run_tasks".to_string()),
            ("log_request".to_string(), "view_logs".to_string()),
        ]
    );
    let mut announced = 0;
    while let Ok(event) = node_events.try_recv() {
        if matches!(event, NodeEvent::RequestRefused { .. }) {
            announced += 1;
        }
    }
    assert_eq!(announced, 4);
    // With `none()` the node does not even report resources or models.
    hub.hub.tick().await.unwrap();
    node.node.report_resources().await.unwrap();
    node.node.advertise_models().await.unwrap();
    assert!(hub.hub.resources(node.id()).await.unwrap().is_none());
    assert!(hub.hub.models().await.unwrap().is_empty());
}

#[tokio::test]
async fn the_hub_refuses_what_it_did_not_grant_a_node() {
    let hub = TestHub::new().await;
    let node = TestNode::new("n", &hub.clock).await;
    // The node would do anything; the hub accepts nothing from it.
    pair(&hub, &node, GrantSet::none(), full_grants()).await;
    let mut events = hub.events();

    // The well-behaved node asks anyway: inference via the hub and a file push.
    let stream = node
        .node
        .infer_via_hub("hub-model", json!({ "prompt": "hi" }))
        .await
        .unwrap();
    assert!(is_refused(&stream.collect().await.unwrap_err()));
    assert!(hub.backend.served.lock().is_empty());
    let source = node.dir.path().join("report.txt");
    std::fs::write(&source, b"report").unwrap();
    assert!(is_refused(
        &node
            .node
            .send_file_to_hub(&source, "report.txt", false)
            .await
            .unwrap_err()
    ));

    // One-way messages a node sends unasked are refused too. (The node above
    // already sent models and a resource report when the session started.)
    let h = hub.hub.clone();
    eventually("four refusals audited", || async {
        h.audit().count("request_refused").await.unwrap() >= 4
    })
    .await;
    let mut seen = refusals(hub.hub.audit()).await;
    seen.sort();
    seen.dedup();
    assert_eq!(
        seen,
        vec![
            ("file_offer".to_string(), "file_transfer".to_string()),
            (
                "inference_request".to_string(),
                "request_inference".to_string()
            ),
            (
                "models_advertise".to_string(),
                "serve_inference".to_string()
            ),
            (
                "resource_report".to_string(),
                "report_resources".to_string()
            ),
        ]
    );
    let device = hub.hub.device(node.id()).await.unwrap().unwrap();
    assert!(
        device.models.is_empty() && device.resources.is_none(),
        "refused reports must not be stored"
    );
    next_event(&mut events, "refusal announced", |e| {
        matches!(e, HubEvent::RequestRefused { .. }).then_some(())
    })
    .await;
    // The node is told, and records it.
    let n = node.node.clone();
    eventually("node told", || async {
        n.audit().count("refused_by_peer").await.unwrap() >= 2
    })
    .await;

    // The hub's own policy also stops it from *using* a node it did not grant.
    assert!(matches!(
        hub.hub.infer(node.id(), "local-llm", json!({})).await,
        Err(BridgeError::NotGranted(Capability::ServeInference))
    ));
    let s = TaskSpec::new(TaskId::new(), json!({}));
    hub.hub.submit_task(s.clone()).await.unwrap();
    hub.hub.tick().await.unwrap();
    assert!(
        hub.hub.leases_for_task(s.task_id).await.unwrap().is_empty(),
        "no lease for a node without run_tasks"
    );
    assert!(matches!(
        hub.hub.assign_task(s.task_id, node.id()).await,
        Err(BridgeError::NotGranted(Capability::RunTasks))
    ));

    // Grant changes are audited and effective on the very next request.
    hub.hub
        .set_grants(node.id(), GrantSet::none().with_request_inference())
        .await
        .unwrap();
    let (chunks, response, _) = node
        .node
        .infer_via_hub("hub-model", json!({ "prompt": "now it works" }))
        .await
        .unwrap()
        .collect()
        .await
        .unwrap();
    assert_eq!(chunks.len(), 3);
    assert_eq!(response.unwrap()["text"], "now it works");
    let changes = hub
        .hub
        .audit()
        .list(Some("grants_changed"), 10)
        .await
        .unwrap();
    assert_eq!(
        changes[0].detail,
        json!({ "before": [], "after": ["request_inference"] })
    );
}

#[tokio::test]
async fn inference_streams_chunks_returns_usage_and_can_be_cancelled() {
    let hub = TestHub::new().await;
    let node = TestNode::new("gpu-box", &hub.clock).await;
    let mut events = hub.events();
    let mut bus = hub.bus.subscribe();
    pair_fully(&hub, &node).await;

    // Model discovery: advertised on connect, updated on change.
    let models = next_event(&mut events, "models", |e| match e {
        HubEvent::ModelsChanged { models, .. } => Some(models.clone()),
        _ => None,
    })
    .await;
    assert_eq!(models, vec![json!({ "id": "local-llm", "context": 8192 })]);
    assert_eq!(
        hub.hub.models().await.unwrap(),
        vec![(node.id(), json!({ "id": "local-llm", "context": 8192 }))]
    );
    assert_eq!(
        hub.hub
            .eligible_nodes(&Requirements {
                model: Some("local-llm".into()),
                ..Default::default()
            })
            .await
            .unwrap(),
        vec![node.id()]
    );
    node.backend.models.lock().push(json!("tiny-embed"));
    // Unchanged lists are not re-sent; the periodic check picks up the change.
    hub.clock.advance(Duration::from_secs(61));
    node.node.heartbeat_now().await.unwrap();
    let n = node.node.clone();
    eventually("heartbeat acknowledged", || async {
        n.heartbeats_acknowledged() >= 1
    })
    .await;
    node.node.tick().await.unwrap();
    let models = next_event(&mut events, "models again", |e| match e {
        HubEvent::ModelsChanged { models, .. } => Some(models.clone()),
        _ => None,
    })
    .await;
    assert_eq!(models.len(), 2);
    assert_eq!(
        hub.hub
            .eligible_nodes(&Requirements {
                model: Some("tiny-embed".into()),
                ..Default::default()
            })
            .await
            .unwrap(),
        vec![node.id()]
    );

    // A streamed request: opaque payload through, chunks in order, usage back.
    let payload = json!({ "prompt": "the quick brown fox", "temperature": 0.2, "nested": { "any": ["thing"] } });
    let mut stream = hub
        .hub
        .infer(node.id(), "local-llm", payload.clone())
        .await
        .unwrap();
    let mut deltas = Vec::new();
    let done = loop {
        match stream.next().await.unwrap() {
            InferenceEvent::Chunk(chunk) => {
                deltas.push(chunk["delta"].as_str().unwrap().to_string())
            }
            other => break other,
        }
    };
    assert_eq!(deltas, vec!["the", "quick", "brown", "fox"]);
    assert_eq!(
        done,
        InferenceEvent::Done {
            response: Some(json!({ "text": "the quick brown fox", "model": "local-llm" })),
            usage: Some(json!({ "input_tokens": 4, "output_tokens": 4 })),
        }
    );
    assert!(stream.next().await.is_none());
    let served = node.backend.served.lock()[0].clone();
    assert_eq!(
        (served.payload, served.requester, served.model.as_str()),
        (payload, hub.identity.device_id, "local-llm")
    );
    // Usage is recorded centrally, on the hub.
    let usage = next_event(&mut events, "usage", |e| match e {
        HubEvent::InferenceCompleted {
            usage,
            model,
            error: None,
            ..
        } if model == "local-llm" => usage.clone(),
        _ => None,
    })
    .await;
    assert_eq!(usage["output_tokens"], 4);
    let logged = loop {
        let event = bus.recv().await.unwrap();
        if event.kind == EventKind::ModelRequestCompleted {
            break event;
        }
    };
    assert_eq!(logged.payload["usage"]["input_tokens"], 4);
    assert_eq!(logged.payload["device_id"], node.id().to_string());

    // A backend error reaches the caller as a failure, not a hang.
    let failed = hub
        .hub
        .infer(node.id(), "local-llm", json!({ "prompt": "fail" }))
        .await
        .unwrap()
        .collect()
        .await;
    assert!(matches!(failed, Err(BridgeError::Transport(m)) if m.contains("model exploded")));

    // Cancellation stops the generation on the node.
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
    stream.cancel().await.unwrap();
    assert_eq!(
        stream.next().await,
        Some(InferenceEvent::Failed("cancelled".into()))
    );
    // Dropping an unfinished stream cancels as well.
    let mut dropped = hub
        .hub
        .infer(node.id(), "local-llm", json!({ "prompt": "x" }))
        .await
        .unwrap();
    assert!(matches!(
        dropped.next().await,
        Some(InferenceEvent::Chunk(_))
    ));
    drop(dropped);
    // A disconnect fails whatever is still in flight.
    let mut orphan = hub
        .hub
        .infer(node.id(), "local-llm", json!({ "prompt": "y" }))
        .await
        .unwrap();
    assert!(matches!(
        orphan.next().await,
        Some(InferenceEvent::Chunk(_))
    ));
    node.node.disconnect().await;
    assert_eq!(
        orphan.next().await,
        Some(InferenceEvent::Failed("disconnected".into()))
    );
    assert!(matches!(
        hub.hub.infer(node.id(), "local-llm", json!({})).await,
        Err(BridgeError::Offline(_))
    ));
}

#[tokio::test]
async fn resource_reports_drive_eligibility() {
    let hub = TestHub::new().await;
    let rust = TestNode::with_toolchains("rust-box", &hub.clock, &["rust-1.100"]).await;
    let web = TestNode::with_toolchains("web-box", &hub.clock, &["node-24"]).await;
    let mut events = hub.events();
    pair_fully(&hub, &rust).await;
    pair_fully(&hub, &web).await;
    for _ in 0..2 {
        next_event(&mut events, "report", |e| {
            matches!(e, HubEvent::ResourcesUpdated { .. }).then_some(())
        })
        .await;
    }

    let snapshot = hub.hub.resources(rust.id()).await.unwrap().unwrap();
    assert_eq!(
        (
            snapshot.cpu.logical_cores,
            snapshot.memory.total_bytes,
            snapshot.gpus.clone()
        ),
        (16, 64 << 30, None)
    );
    assert_eq!(snapshot.toolchains, vec!["rust-1.100".to_string()]);

    let needs = |toolchain: &str| Requirements {
        toolchains: vec![toolchain.into()],
        ..Default::default()
    };
    assert_eq!(
        hub.hub.eligible_nodes(&needs("rust-1.100")).await.unwrap(),
        vec![rust.id()]
    );
    assert_eq!(
        hub.hub.eligible_nodes(&needs("node-24")).await.unwrap(),
        vec![web.id()]
    );
    assert!(
        hub.hub
            .eligible_nodes(&needs("go-1.30"))
            .await
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        hub.hub
            .eligible_nodes(&Requirements::default())
            .await
            .unwrap()
            .len(),
        2
    );
    let too_much = Requirements {
        min_available_memory_bytes: Some(1 << 40),
        ..Default::default()
    };
    assert!(hub.hub.eligible_nodes(&too_much).await.unwrap().is_empty());
    // GPU figures are unknown on these nodes, and unknown never satisfies.
    let vram = Requirements {
        min_vram_bytes: Some(1),
        ..Default::default()
    };
    let verdicts = hub.hub.node_eligibility(&vram).await.unwrap();
    assert!(
        verdicts
            .iter()
            .all(|(_, v)| v.as_ref().is_err_and(|why| why == "GPU inventory unknown"))
    );

    // Scheduling uses the same check: the task goes to the node with the toolchain.
    let s = TaskSpec {
        requirements: needs("node-24"),
        ..TaskSpec::new(TaskId::new(), json!({}))
    };
    hub.hub.submit_task(s.clone()).await.unwrap();
    web.executor.wait_started(1).await;
    assert_eq!(rust.executor.started_count(), 0);

    // Periodic reports build a bounded history (60 kept).
    for _ in 0..70 {
        hub.clock.advance(Duration::from_secs(1));
        rust.node.report_resources().await.unwrap();
    }
    let h = hub.hub.clone();
    let id = rust.id();
    eventually("history filled", || async {
        h.resource_history(id, 500).await.unwrap().len() == 60
    })
    .await;
    let history = hub.hub.resource_history(rust.id(), 500).await.unwrap();
    assert!(history.windows(2).all(|w| w[0].0 >= w[1].0), "newest first");
    assert_eq!(
        hub.hub.resource_history(rust.id(), 5).await.unwrap().len(),
        5
    );

    // An offline node is not eligible, whatever it last reported.
    disconnect(&hub, &rust).await;
    assert!(
        hub.hub
            .eligible_nodes(&needs("rust-1.100"))
            .await
            .unwrap()
            .is_empty()
    );
    assert!(
        hub.hub.resources(rust.id()).await.unwrap().is_some(),
        "the last snapshot is kept for display"
    );
}

#[tokio::test]
async fn files_are_transferred_verified_and_confined() {
    let hub = TestHub::new().await;
    let node = TestNode::new("n", &hub.clock).await;
    pair(
        &hub,
        &node,
        full_grants(),
        full_grants().with_file_transfer(node.file_grant()),
    )
    .await;
    let mut node_events = node.node.subscribe();

    // Several chunks, nested target directory.
    let data = bytes(FILE_CHUNK_BYTES * 3 + 1234);
    let source = hub.dir.path().join("model.gguf");
    std::fs::write(&source, &data).unwrap();
    let receipt = hub
        .hub
        .send_file(node.id(), &source, "models/v1/model.gguf", false)
        .await
        .unwrap();
    assert_eq!(
        (receipt.size, receipt.sha256.clone(), receipt.resumed_from),
        (data.len() as u64, sha(&data), 0)
    );
    assert_eq!(
        std::fs::read(node.inbox().join("models").join("v1").join("model.gguf")).unwrap(),
        data
    );
    let (path, size) = next_event(&mut node_events, "received", |e| match e {
        NodeEvent::FileReceived { path, size } => Some((path.clone(), *size)),
        _ => None,
    })
    .await;
    assert!(path.ends_with("model.gguf"));
    assert_eq!(size, data.len() as u64);
    wait_audit(node.node.audit(), "file_received", 1).await;
    wait_audit(hub.hub.audit(), "file_sent", 1).await;

    // An empty file works too.
    let empty = hub.dir.path().join("empty");
    std::fs::write(&empty, b"").unwrap();
    hub.hub
        .send_file(node.id(), &empty, "empty.txt", false)
        .await
        .unwrap();
    assert_eq!(std::fs::read(node.inbox().join("empty.txt")).unwrap(), b"");

    // No silent overwrite; too large is refused before any data flows.
    let err = hub
        .hub
        .send_file(node.id(), &source, "models/v1/model.gguf", true)
        .await
        .unwrap_err();
    assert!(
        matches!(err, BridgeError::Transfer(ref m) if m.contains("already exists")),
        "{err}"
    );
    let big = hub.dir.path().join("big.bin");
    std::fs::write(&big, bytes(4 * 1024 * 1024 + 1)).unwrap();
    let err = hub
        .hub
        .send_file(node.id(), &big, "big.bin", false)
        .await
        .unwrap_err();
    assert!(
        matches!(err, BridgeError::Transfer(ref m) if m.contains("exceeds the granted maximum")),
        "{err}"
    );
    assert!(!node.inbox().join("big.bin").exists());

    // The sender-side API refuses obviously bad paths locally...
    assert!(matches!(
        hub.hub
            .send_file(node.id(), &source, "../escape.bin", false)
            .await,
        Err(BridgeError::PathRejected(_))
    ));

    // ...but the receiver is the one that must not trust the peer. A raw hub
    // impersonation is not possible (the key is pinned), so drive the node's
    // receiver through the hub's own session with hand-made offers instead:
    // the other direction, a raw *node* against the hub's receiver.
    let inbox = hub.inbox();
    hub.hub
        .set_grants(
            node.id(),
            full_grants().with_file_transfer(FileGrant {
                root: inbox.clone(),
                max_file_bytes: 1024,
                allow_overwrite: false,
            }),
        )
        .await
        .unwrap();
    disconnect(&hub, &node).await;
    let mut rogue = raw_paired_session(&hub, &node.identity).await;
    let outside = hub.dir.path().join("outside.txt");
    let escapes = [
        "../outside.txt".to_string(),
        "..\\outside.txt".to_string(),
        "a/../../outside.txt".to_string(),
        outside.display().to_string(),
        "/outside.txt".to_string(),
        "\\\\localhost\\c$\\outside.txt".to_string(),
        "C:outside.txt".to_string(),
        "ok.txt:hidden".to_string(),
        "NUL".to_string(),
        "con.txt".to_string(),
        ".aai-partial/x.part".to_string(),
        "trailing.".to_string(),
    ];
    for path in &escapes {
        let transfer_id = Uuid::now_v7();
        rogue
            .send(Message::FileOffer {
                transfer_id,
                path: path.clone(),
                size: 4,
                sha256: sha(b"evil"),
                overwrite: true,
            })
            .await;
        let (ok, error) = rogue
            .recv_until("file done", |m| match m {
                Message::FileDone {
                    transfer_id: id,
                    ok,
                    error,
                } if *id == transfer_id => Some((*ok, error.clone())),
                _ => None,
            })
            .await;
        assert!(!ok, "{path:?} must be refused");
        assert!(error.unwrap().contains("path rejected"), "{path:?}");
        // Sending data anyway changes nothing.
        rogue
            .send(Message::FileChunk {
                transfer_id,
                offset: 0,
                data: b"evil".to_vec(),
            })
            .await;
        rogue.send(Message::FileEnd { transfer_id }).await;
    }
    // More bytes than announced, and content that does not match its hash.
    let transfer_id = Uuid::now_v7();
    rogue
        .send(Message::FileOffer {
            transfer_id,
            path: "small.txt".into(),
            size: 4,
            sha256: sha(b"good"),
            overwrite: false,
        })
        .await;
    rogue
        .recv_until("accept", |m| {
            matches!(m, Message::FileAccept { .. }).then_some(())
        })
        .await;
    rogue
        .send(Message::FileChunk {
            transfer_id,
            offset: 0,
            data: b"way too much data".to_vec(),
        })
        .await;
    let error = rogue
        .recv_until("overflow refused", |m| match m {
            Message::FileDone {
                ok: false, error, ..
            } => error.clone(),
            _ => None,
        })
        .await;
    assert!(error.contains("more data than the announced"));
    let transfer_id = Uuid::now_v7();
    rogue
        .send(Message::FileOffer {
            transfer_id,
            path: "small.txt".into(),
            size: 4,
            sha256: sha(b"good"),
            overwrite: false,
        })
        .await;
    rogue
        .recv_until("accept", |m| {
            matches!(m, Message::FileAccept { .. }).then_some(())
        })
        .await;
    rogue
        .send(Message::FileChunk {
            transfer_id,
            offset: 0,
            data: b"evil".to_vec(),
        })
        .await;
    rogue.send(Message::FileEnd { transfer_id }).await;
    let error = rogue
        .recv_until("hash refused", |m| match m {
            Message::FileDone {
                ok: false, error, ..
            } => error.clone(),
            _ => None,
        })
        .await;
    assert!(error.contains("sha256 mismatch"));
    // Over the cap.
    let transfer_id = Uuid::now_v7();
    rogue
        .send(Message::FileOffer {
            transfer_id,
            path: "huge.bin".into(),
            size: 1025,
            sha256: sha(b""),
            overwrite: false,
        })
        .await;
    rogue
        .recv_until("cap refused", |m| {
            matches!(m, Message::FileDone { ok: false, .. }).then_some(())
        })
        .await;

    // After all that: nothing outside the root, nothing in it but the partial directory.
    assert!(!outside.exists());
    assert!(!hub.dir.path().join("inbox").join("small.txt").exists());
    let entries: Vec<String> = std::fs::read_dir(&inbox)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(entries, vec![PARTIAL_DIR.to_string()]);
    let rejected = hub
        .hub
        .audit()
        .count("file_transfer_rejected")
        .await
        .unwrap();
    assert_eq!(
        rejected,
        escapes.len() as i64 + 1,
        "every refused offer is audited"
    );
    wait_audit(hub.hub.audit(), "file_transfer_failed", 2).await;
}

#[tokio::test]
async fn an_interrupted_transfer_resumes_where_it_stopped() {
    let hub = TestHub::new().await;
    let node = TestNode::new("n", &hub.clock).await;
    let inbox = hub.inbox();
    let grant = FileGrant {
        root: inbox.clone(),
        max_file_bytes: 1 << 20,
        allow_overwrite: false,
    };
    pair(
        &hub,
        &node,
        full_grants().with_file_transfer(grant),
        full_grants(),
    )
    .await;
    let data = bytes(FILE_CHUNK_BYTES * 4 + 99);
    let digest = sha(&data);
    let source = node.dir.path().join("artifact.zip");
    std::fs::write(&source, &data).unwrap();

    // First attempt, by hand: two chunks, then the connection drops.
    disconnect(&hub, &node).await;
    let mut partial = raw_paired_session(&hub, &node.identity).await;
    let transfer_id = Uuid::now_v7();
    partial
        .send(Message::FileOffer {
            transfer_id,
            path: "artifacts/artifact.zip".into(),
            size: data.len() as u64,
            sha256: digest.clone(),
            overwrite: false,
        })
        .await;
    let offset = partial
        .recv_until("accept", |m| match m {
            Message::FileAccept { resume_offset, .. } => Some(*resume_offset),
            _ => None,
        })
        .await;
    assert_eq!(offset, 0);
    for i in 0..2 {
        let start = i * FILE_CHUNK_BYTES;
        partial
            .send(Message::FileChunk {
                transfer_id,
                offset: start as u64,
                data: data[start..start + FILE_CHUNK_BYTES].to_vec(),
            })
            .await;
    }
    // Make sure both chunks were processed before cutting the line.
    partial
        .send(Message::Heartbeat {
            seq: 9,
            leases: vec![],
        })
        .await;
    partial
        .recv_until("heartbeat ack", |m| {
            matches!(m, Message::HeartbeatAck { seq: 9, .. }).then_some(())
        })
        .await;
    partial.close().await;
    let (h, id) = (hub.hub.clone(), node.id());
    eventually("offline", || async { !h.is_online(id) }).await;
    assert!(
        !inbox.join("artifacts").join("artifact.zip").exists(),
        "an incomplete file is never visible at its final path"
    );
    let part = inbox
        .join(PARTIAL_DIR)
        .join(format!("{digest}-{}.part", data.len()));
    assert_eq!(
        std::fs::metadata(&part).unwrap().len(),
        2 * FILE_CHUNK_BYTES as u64
    );

    // Second attempt through the real node: only the rest is sent.
    reconnect(&hub, &node).await;
    let receipt = node
        .node
        .send_file_to_hub(&source, "artifacts/artifact.zip", false)
        .await
        .unwrap();
    assert_eq!(receipt.resumed_from, 2 * FILE_CHUNK_BYTES as u64);
    assert_eq!(
        std::fs::read(inbox.join("artifacts").join("artifact.zip")).unwrap(),
        data
    );
    assert!(!part.exists());
    let started = hub
        .hub
        .audit()
        .list(Some("file_transfer_started"), 10)
        .await
        .unwrap();
    assert_eq!(
        started[1].detail["resume_offset"],
        2 * FILE_CHUNK_BYTES as u64
    );

    // A corrupted partial is caught by the final hash and thrown away.
    let other = bytes(FILE_CHUNK_BYTES + 7);
    let other_digest = sha(&other);
    std::fs::write(
        inbox
            .join(PARTIAL_DIR)
            .join(format!("{other_digest}-{}.part", other.len())),
        b"not the real prefix",
    )
    .unwrap();
    let other_source = node.dir.path().join("other.bin");
    std::fs::write(&other_source, &other).unwrap();
    let err = node
        .node
        .send_file_to_hub(&other_source, "other.bin", false)
        .await
        .unwrap_err();
    assert!(
        matches!(err, BridgeError::Transfer(ref m) if m.contains("sha256 mismatch")),
        "{err}"
    );
    assert!(!inbox.join("other.bin").exists());
    // The retry starts clean and succeeds.
    let receipt = node
        .node
        .send_file_to_hub(&other_source, "other.bin", false)
        .await
        .unwrap();
    assert_eq!(receipt.resumed_from, 0);
    assert_eq!(std::fs::read(inbox.join("other.bin")).unwrap(), other);
}

#[tokio::test]
async fn logs_can_be_read_with_the_grant() {
    let hub = TestHub::new().await;
    let node = TestNode::new("n", &hub.clock).await;
    pair_fully(&hub, &node).await;
    let lines = hub.hub.fetch_logs(node.id(), 3).await.unwrap();
    assert_eq!(lines, vec!["log line 7", "log line 8", "log line 9"]);
    node.node
        .set_hub_grants(hub.identity.device_id, GrantSet::default())
        .await
        .unwrap();
    assert!(is_refused(
        &hub.hub.fetch_logs(node.id(), 3).await.unwrap_err()
    ));
    wait_audit(node.node.audit(), "grants_changed", 1).await;
    disconnect(&hub, &node).await;
    assert!(matches!(
        hub.hub.fetch_logs(node.id(), 3).await,
        Err(BridgeError::Offline(_))
    ));
}
