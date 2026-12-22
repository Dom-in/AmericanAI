//! Shared fixtures: a hub and nodes with separate file-backed databases, a
//! manual clock, scripted application traits, and a raw protocol peer for
//! saying things a well-behaved node never would.

use aai_bridge::app::{
    CancelSignal, ChunkSink, InferenceBackend, InferenceOutcome, InferenceRequest, LeasedTask,
    LogSource, TaskContext, TaskExecutor,
};
use aai_bridge::clock::{Clock, ManualClock};
use aai_bridge::grants::{FileGrant, GrantSet};
use aai_bridge::hub::{BridgeHub, HubConfig, HubEvent};
use aai_bridge::identity::{DeviceIdentity, MemoryKeyStore};
use aai_bridge::node::{BridgeNode, NodeConfig};
use aai_bridge::protocol::{
    Hello, LeaseId, LeaseOffer, Message, PROTOCOL_MAX, PROTOCOL_MIN, PairingRequest, TaskOutcome,
};
use aai_bridge::resources::{NodeInventory, ResourceProbe, ResourceSnapshot, StaticInventory};
use aai_bridge::transport::{Connection, FrameSink, FrameSource, memory};
use aai_bridge::{BridgeError, BridgeResult};
use aai_core::EventBus;
use aai_core::id::DeviceId;
use aai_storage::Db;
use async_trait::async_trait;
use parking_lot::Mutex;
use serde_json::{Value, json};
use std::future::Future;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tempfile::TempDir;
use tokio::sync::{broadcast, watch};

/// Poll `condition` every couple of milliseconds until it holds.
pub async fn eventually<F, Fut>(what: &str, mut condition: F)
where
    F: FnMut() -> Fut,
    Fut: Future<Output = bool>,
{
    for _ in 0..2500 {
        if condition().await {
            return;
        }
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
    panic!("timed out waiting for: {what}");
}

/// Audit rows are written right after the state change they describe, so a
/// test that has just observed the state change waits for the row.
pub async fn wait_audit(log: &aai_bridge::audit::AuditLog, action: &str, expected: i64) {
    let mut last = -1;
    for _ in 0..2500 {
        last = log.count(action).await.unwrap();
        if last == expected {
            return;
        }
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
    panic!("audit action {action}: expected {expected} rows, found {last}");
}

/// Wait for the first event matching `pick`.
pub async fn next_event<E: Clone, T>(
    rx: &mut broadcast::Receiver<E>,
    what: &str,
    mut pick: impl FnMut(&E) -> Option<T>,
) -> T {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        match tokio::time::timeout_at(deadline, rx.recv()).await {
            Ok(Ok(event)) => {
                if let Some(found) = pick(&event) {
                    return found;
                }
            }
            Ok(Err(e)) => panic!("event stream ended while waiting for {what}: {e}"),
            Err(_) => panic!("timed out waiting for event: {what}"),
        }
    }
}

/// Limits of [`TestHub`]: for a peer to read, and to confirm a stop.
pub const REQUEST_TIMEOUT: Duration = Duration::from_secs(5);
pub const HALT_TIMEOUT: Duration = Duration::from_secs(5);

pub struct TestHub {
    pub hub: BridgeHub,
    pub db: Db,
    pub clock: ManualClock,
    pub bus: EventBus,
    pub identity: DeviceIdentity,
    pub dir: TempDir,
    pub backend: Arc<TestBackend>,
}

impl TestHub {
    pub async fn new() -> Self {
        Self::with_clock(ManualClock::default()).await
    }

    pub async fn with_clock(clock: ManualClock) -> Self {
        Self::build(clock, false).await
    }

    /// Like the desktop app: a pairing counts only once the owner confirmed it.
    pub async fn confirming() -> Self {
        Self::build(ManualClock::default(), true).await
    }

    /// The hub reads `hub_clock`; nodes made with `&hub.clock` still share `clock`.
    pub async fn with_hub_clock(clock: ManualClock, hub_clock: Arc<dyn Clock>) -> Self {
        Self::build_with(clock, hub_clock, false).await
    }

    async fn build(clock: ManualClock, confirm: bool) -> Self {
        let hub_clock = Arc::new(clock.clone());
        Self::build_with(clock, hub_clock, confirm).await
    }

    async fn build_with(clock: ManualClock, hub_clock: Arc<dyn Clock>, confirm: bool) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("hub.db")).await.unwrap();
        let identity = DeviceIdentity::load_or_create(&db, &MemoryKeyStore::new(), "hub")
            .await
            .unwrap();
        let bus = EventBus::new(256);
        let backend = Arc::new(TestBackend::new("hub-model"));
        let hub = build_hub(&db, &identity, hub_clock, &bus, &backend, confirm).await;
        Self {
            hub,
            db,
            clock,
            bus,
            identity,
            dir,
            backend,
        }
    }

    /// Simulate a hub process restart: same database, same identity, no sessions.
    pub async fn restart(&mut self) {
        self.hub.shutdown().await;
        self.hub = build_hub(
            &self.db,
            &self.identity,
            Arc::new(self.clock.clone()),
            &self.bus,
            &self.backend,
            false,
        )
        .await;
    }

    pub fn events(&self) -> broadcast::Receiver<HubEvent> {
        self.hub.subscribe()
    }

    /// Directory nodes may push files into, once granted.
    pub fn inbox(&self) -> PathBuf {
        let path = self.dir.path().join("inbox");
        std::fs::create_dir_all(&path).unwrap();
        path
    }
}

async fn build_hub(
    db: &Db,
    identity: &DeviceIdentity,
    clock: Arc<dyn Clock>,
    bus: &EventBus,
    backend: &Arc<TestBackend>,
    confirm_pairing: bool,
) -> BridgeHub {
    BridgeHub::builder(db.clone(), identity.clone())
        .clock(clock)
        .config(HubConfig {
            heartbeat_interval: Duration::from_secs(10),
            heartbeat_timeout: Duration::from_secs(30),
            handshake_timeout: Duration::from_secs(2),
            request_timeout: REQUEST_TIMEOUT,
            halt_timeout: HALT_TIMEOUT,
            confirm_pairing,
            ..HubConfig::default()
        })
        .event_bus(bus.clone())
        .inference_backend(backend.clone())
        .build()
        .await
        .unwrap()
}

pub struct TestNode {
    pub node: BridgeNode,
    pub db: Db,
    pub clock: ManualClock,
    pub identity: DeviceIdentity,
    pub dir: TempDir,
    pub executor: Arc<TestExecutor>,
    pub backend: Arc<TestBackend>,
    pub toolchains: Vec<String>,
}

impl TestNode {
    pub async fn new(name: &str, clock: &ManualClock) -> Self {
        Self::with_toolchains(name, clock, &["rust-1.100"]).await
    }

    pub async fn with_toolchains(name: &str, clock: &ManualClock, toolchains: &[&str]) -> Self {
        Self::build(name, clock, toolchains, false).await
    }

    /// Like the desktop app: a pairing counts only once the owner confirmed it.
    pub async fn confirming(name: &str, clock: &ManualClock) -> Self {
        Self::build(name, clock, &["rust-1.100"], true).await
    }

    async fn build(name: &str, clock: &ManualClock, toolchains: &[&str], confirm: bool) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("node.db")).await.unwrap();
        let identity = DeviceIdentity::load_or_create(&db, &MemoryKeyStore::new(), name)
            .await
            .unwrap();
        let executor = Arc::new(TestExecutor::new(name));
        let backend = Arc::new(TestBackend::new("local-llm"));
        let toolchains: Vec<String> = toolchains.iter().map(|s| s.to_string()).collect();
        let node = build_node(
            &db,
            &identity,
            clock,
            &executor,
            &backend,
            &toolchains,
            confirm,
        )
        .await;
        Self {
            node,
            db,
            clock: clock.clone(),
            identity,
            dir,
            executor,
            backend,
            toolchains,
        }
    }

    /// Simulate a node process restart: the old instance's executors are
    /// abandoned (as a killed process would), a new instance opens the same
    /// database with a fresh executor.
    pub async fn restart(&mut self) {
        self.node.disconnect().await;
        self.executor = Arc::new(TestExecutor::new(&self.identity.name));
        self.node = build_node(
            &self.db,
            &self.identity,
            &self.clock,
            &self.executor,
            &self.backend,
            &self.toolchains,
            false,
        )
        .await;
    }

    pub fn id(&self) -> DeviceId {
        self.identity.device_id
    }

    pub fn inbox(&self) -> PathBuf {
        let path = self.dir.path().join("inbox");
        std::fs::create_dir_all(&path).unwrap();
        path
    }

    pub fn file_grant(&self) -> FileGrant {
        FileGrant {
            root: self.inbox(),
            max_file_bytes: 4 * 1024 * 1024,
            allow_overwrite: false,
        }
    }
}

async fn build_node(
    db: &Db,
    identity: &DeviceIdentity,
    clock: &ManualClock,
    executor: &Arc<TestExecutor>,
    backend: &Arc<TestBackend>,
    toolchains: &[String],
    confirm_pairing: bool,
) -> BridgeNode {
    let inventory = Arc::new(StaticInventory {
        toolchains: toolchains.to_vec(),
    });
    BridgeNode::builder(db.clone(), identity.clone())
        .clock(Arc::new(clock.clone()))
        .config(NodeConfig {
            handshake_timeout: Duration::from_secs(2),
            request_timeout: Duration::from_secs(5),
            resource_interval: Duration::from_secs(30),
            models_interval: Duration::from_secs(60),
            confirm_pairing,
            ..NodeConfig::default()
        })
        .executor(executor.clone())
        .inference_backend(backend.clone())
        .resource_probe(Arc::new(TestProbe {
            clock: clock.clone(),
            inventory: inventory.clone(),
        }))
        .inventory(inventory)
        .log_source(Arc::new(TestLogs))
        .build()
        .await
        .unwrap()
}

/// Everything granted in both directions (file transfer aside).
pub fn full_grants() -> GrantSet {
    GrantSet::default()
        .with_run_tasks()
        .with_serve_inference()
        .with_request_inference()
        .with_view_logs()
}

/// A fresh in-memory connection between `node` and `hub`, handshaken on both ends.
pub async fn connect(
    hub: &TestHub,
    node: &TestNode,
) -> (BridgeResult<DeviceId>, BridgeResult<DeviceId>) {
    let (node_side, hub_side) =
        memory::pair(node.identity.public_key, hub.identity.public_key).unwrap();
    tokio::join!(
        hub.hub.accept(Box::new(hub_side)),
        node.node.connect(Box::new(node_side))
    )
}

/// Pair `node` with `hub` granting `hub_grants` (hub -> node policy) and
/// `node_grants` (what the node allows the hub), leaving them connected.
pub async fn pair(hub: &TestHub, node: &TestNode, hub_grants: GrantSet, node_grants: GrantSet) {
    let ticket = hub.hub.create_pairing_ticket(hub_grants).await.unwrap();
    let (node_side, hub_side) =
        memory::pair(node.identity.public_key, hub.identity.public_key).unwrap();
    let (accepted, paired) = tokio::join!(
        hub.hub.accept(Box::new(hub_side)),
        node.node.pair(Box::new(node_side), &ticket, node_grants)
    );
    assert_eq!(accepted.unwrap(), node.id());
    assert_eq!(paired.unwrap(), hub.identity.device_id);
    let hub_handle = hub.hub.clone();
    let id = node.id();
    eventually("node online after pairing", || async {
        hub_handle.is_online(id)
    })
    .await;
}

/// Pair with everything granted both ways.
pub async fn pair_fully(hub: &TestHub, node: &TestNode) {
    pair(hub, node, full_grants(), full_grants()).await;
}

/// Disconnect from the node's side and wait until the hub noticed.
pub async fn disconnect(hub: &TestHub, node: &TestNode) {
    node.node.disconnect().await;
    let (h, id, n) = (hub.hub.clone(), node.id(), node.node.clone());
    eventually("hub sees the node offline", || async {
        !h.is_online(id) && !n.is_connected()
    })
    .await;
}

pub async fn reconnect(hub: &TestHub, node: &TestNode) {
    let (accepted, connected) = connect(hub, node).await;
    accepted.unwrap();
    connected.unwrap();
}

// ---------------------------------------------------------------------------
// Scripted application traits
// ---------------------------------------------------------------------------

/// An executor whose tasks block until the test releases them.
pub struct TestExecutor {
    name: String,
    go: watch::Sender<bool>,
    pub started: Mutex<Vec<LeasedTask>>,
    pub cancelled: Mutex<Vec<LeaseId>>,
    pub refuse: Mutex<Option<String>>,
    pub panic_on_run: Mutex<bool>,
}

impl TestExecutor {
    pub fn new(name: &str) -> Self {
        Self {
            name: name.to_string(),
            go: watch::channel(false).0,
            started: Mutex::new(Vec::new()),
            cancelled: Mutex::new(Vec::new()),
            refuse: Mutex::new(None),
            panic_on_run: Mutex::new(false),
        }
    }

    /// Let every running (and future) task finish.
    pub fn release(&self) {
        self.go.send_replace(true);
    }

    pub fn started_count(&self) -> usize {
        self.started.lock().len()
    }

    pub async fn wait_started(&self, n: usize) {
        eventually("executor started", || async { self.started_count() >= n }).await;
    }

    pub async fn wait_cancelled(&self, n: usize) {
        eventually("executor cancelled", || async {
            self.cancelled.lock().len() >= n
        })
        .await;
    }
}

#[async_trait]
impl TaskExecutor for TestExecutor {
    async fn can_accept(&self, _offer: &LeaseOffer) -> Result<(), String> {
        match self.refuse.lock().clone() {
            Some(reason) => Err(reason),
            None => Ok(()),
        }
    }

    async fn execute(&self, task: LeasedTask, ctx: TaskContext) -> TaskOutcome {
        let (lease, token, resumed) = (task.lease_id, task.fencing_token, task.resumed);
        self.started.lock().push(task);
        if *self.panic_on_run.lock() {
            panic!("executor exploded (expected in this test)");
        }
        ctx.status("WORKING").await;
        ctx.progress(0.5, Some("halfway".into())).await;
        ctx.log("info", "compiling").await;
        let mut go = self.go.subscribe();
        let mut cancel = ctx.cancel_signal();
        tokio::select! {
            _ = go.wait_for(|g| *g) => {}
            _ = cancel.cancelled() => {
                self.cancelled.lock().push(lease);
                return TaskOutcome::canceled();
            }
        }
        TaskOutcome::completed(json!({ "by": self.name, "token": token, "resumed": resumed }))
    }
}

/// An inference backend that streams the words of the prompt back.
pub struct TestBackend {
    pub models: Mutex<Vec<Value>>,
    pub hold: Mutex<bool>,
    pub cancelled: Mutex<u32>,
    pub served: Mutex<Vec<InferenceRequest>>,
}

impl TestBackend {
    pub fn new(model: &str) -> Self {
        Self {
            models: Mutex::new(vec![json!({ "id": model, "context": 8192 })]),
            hold: Mutex::new(false),
            cancelled: Mutex::new(0),
            served: Mutex::new(Vec::new()),
        }
    }
}

#[async_trait]
impl InferenceBackend for TestBackend {
    async fn models(&self) -> Vec<Value> {
        self.models.lock().clone()
    }

    async fn infer(
        &self,
        request: InferenceRequest,
        chunks: Arc<dyn ChunkSink>,
        mut cancel: CancelSignal,
    ) -> Result<InferenceOutcome, String> {
        self.served.lock().push(request.clone());
        let prompt = request.payload["prompt"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        if prompt == "fail" {
            return Err("model exploded".into());
        }
        let mut words = 0u64;
        for word in prompt.split_whitespace() {
            if !chunks.send(json!({ "delta": word })).await {
                return Err("requester gone".into());
            }
            words += 1;
        }
        if *self.hold.lock() {
            cancel.cancelled().await;
            *self.cancelled.lock() += 1;
            return Err("cancelled".into());
        }
        Ok(InferenceOutcome {
            response: Some(json!({ "text": prompt, "model": request.model })),
            usage: Some(json!({ "input_tokens": words, "output_tokens": words })),
        })
    }
}

pub struct TestProbe {
    pub clock: ManualClock,
    pub inventory: Arc<StaticInventory>,
}

#[async_trait]
impl ResourceProbe for TestProbe {
    async fn snapshot(&self) -> BridgeResult<ResourceSnapshot> {
        Ok(ResourceSnapshot {
            at: self.clock.now(),
            hostname: Some("test-node".into()),
            os: Some("TestOS 1".into()),
            cpu: aai_bridge::resources::CpuInfo {
                logical_cores: 16,
                usage_percent: Some(3.0),
            },
            memory: aai_bridge::resources::MemoryInfo {
                total_bytes: 64 << 30,
                available_bytes: 48 << 30,
            },
            disks: vec![aai_bridge::resources::DiskInfo {
                mount_point: "C:\\".into(),
                total_bytes: 1 << 40,
                available_bytes: 1 << 39,
            }],
            gpus: None,
            toolchains: self.inventory.toolchains(),
            running_models: vec![],
            running_agents: vec!["agent-7".into()],
        })
    }
}

pub struct TestLogs;

#[async_trait]
impl LogSource for TestLogs {
    async fn tail(&self, max_lines: u32) -> Vec<String> {
        (0..10u32)
            .map(|i| format!("log line {i}"))
            .rev()
            .take(max_lines as usize)
            .rev()
            .collect()
    }
}

// ---------------------------------------------------------------------------
// Raw protocol peer
// ---------------------------------------------------------------------------

/// Speaks the wire protocol directly, bypassing `BridgeNode`.
pub struct RawPeer {
    sink: Box<dyn FrameSink>,
    source: Box<dyn FrameSource>,
}

impl RawPeer {
    pub fn new(connection: Box<dyn Connection>) -> Self {
        let (sink, source) = connection.split();
        Self { sink, source }
    }

    pub async fn send(&mut self, message: Message) {
        self.sink.send(&message.encode().unwrap()).await.unwrap();
    }

    pub async fn send_bytes(&mut self, bytes: &[u8]) {
        self.sink.send(bytes).await.unwrap();
    }

    /// Next message, or `None` when the hub closed the session.
    pub async fn recv(&mut self) -> Option<Message> {
        let frame = tokio::time::timeout(Duration::from_secs(5), self.source.recv())
            .await
            .expect("raw peer timed out")
            .unwrap()?;
        Some(Message::decode(&frame).unwrap())
    }

    /// Skip messages until one matches.
    pub async fn recv_until<T>(
        &mut self,
        what: &str,
        mut pick: impl FnMut(&Message) -> Option<T>,
    ) -> T {
        loop {
            let message = self
                .recv()
                .await
                .unwrap_or_else(|| panic!("session closed while waiting for {what}"));
            if let Some(found) = pick(&message) {
                return found;
            }
        }
    }

    pub async fn close(mut self) {
        self.sink.close().await;
    }
}

pub fn hello(identity: &DeviceIdentity, pairing: Option<PairingRequest>) -> Hello {
    Hello {
        min_version: PROTOCOL_MIN,
        max_version: PROTOCOL_MAX,
        device_id: identity.device_id,
        device_name: identity.name.clone(),
        pairing,
    }
}

/// Open a raw session as `identity`: returns the peer, the hub's verdict on
/// the handshake, and the hub's first reply (`HelloAck` or `Reject`).
pub async fn raw_session(
    hub: &TestHub,
    identity: &DeviceIdentity,
    hello: Hello,
) -> (RawPeer, BridgeResult<DeviceId>, Option<Message>) {
    let (peer_side, hub_side) = memory::pair(identity.public_key, hub.identity.public_key).unwrap();
    let mut peer = RawPeer::new(Box::new(peer_side));
    let hub_handle = hub.hub.clone();
    let accept = tokio::spawn(async move { hub_handle.accept(Box::new(hub_side)).await });
    peer.send(Message::Hello(hello)).await;
    let reply = peer.recv().await;
    let verdict = accept.await.unwrap();
    (peer, verdict, reply)
}

/// A raw session for an identity that is already paired with the hub.
pub async fn raw_paired_session(hub: &TestHub, identity: &DeviceIdentity) -> RawPeer {
    let (peer, verdict, reply) = raw_session(hub, identity, hello(identity, None)).await;
    verdict.unwrap();
    assert!(matches!(reply, Some(Message::HelloAck(_))), "{reply:?}");
    peer
}

pub fn is_refused(error: &BridgeError) -> bool {
    matches!(error, BridgeError::Refused(_))
}
