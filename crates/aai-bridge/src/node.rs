//! A Bridge node: a machine that lends its hardware to a hub.
//!
//! The node always dials out (no inbound port), authenticates the hub by its
//! pinned key, and from then on only ever acts on typed requests the local
//! grant set allows. Leased tasks run through the application's
//! [`TaskExecutor`]; accepted leases and finished-but-unacknowledged results
//! are persisted so they survive a restart. The node is headless: nothing
//! here needs a UI.
//!
//! **Self-fencing.** For leases with a time limit the node keeps its own
//! deadline: the moment it *sent* the last acknowledged heartbeat plus the
//! TTL. That is never later than the hub's deadline (which starts when the
//! heartbeat *arrives* and adds a grace period), so a node cut off from its
//! hub stops working before the hub hands the task to someone else.

use crate::app::{
    CancelHandle, CancelSignal, InferenceBackend, LeasedTask, LogSource, TaskContext, TaskExecutor,
    TaskUpdateSink,
};
use crate::audit::{AuditLog, AuditOutcome};
use crate::backoff::Backoff;
use crate::clock::{Clock, SystemClock, add_ms};
use crate::error::{BridgeError, BridgeResult, PairingFailure};
use crate::files::FileReceipt;
use crate::grants::{Capability, GrantSet};
use crate::held::{HeldLease, HeldRepo};
use crate::identity::DeviceIdentity;
use crate::link::{CommonOutcome, InferenceStream, Link, LinkHandler, LinkParams, Services};
use crate::pairing::PairingTicket;
use crate::peers::{PeerRecord, PeerRepo, PeerRole, PeerStatus};
use crate::protocol::{
    CloseReason, HALT_ACK_VERSION, HeldLeaseInfo, Hello, LeaseId, LeaseOffer, Message,
    PROTOCOL_MAX, PROTOCOL_MIN, PairingRequest, RejectReason, RevokeReason, TaskOutcome,
    TaskUpdate,
};
use crate::resources::{NodeInventory, ResourceProbe};
use crate::transport::{Connection, Dialer};
use aai_core::id::{DeviceId, TaskId};
use aai_storage::Db;
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use parking_lot::Mutex;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tokio::sync::broadcast;

/// Heartbeat send times remembered while waiting for their acknowledgement.
const MAX_PENDING_HEARTBEATS: usize = 32;

#[derive(Debug, Clone)]
pub struct NodeConfig {
    pub handshake_timeout: Duration,
    pub request_timeout: Duration,
    /// How often a resource snapshot is sent.
    pub resource_interval: Duration,
    /// How often the inference backend is polled for a changed model list.
    pub models_interval: Duration,
    /// Leased tasks executing at once; further offers are declined.
    pub max_concurrent_tasks: usize,
    pub backoff_base: Duration,
    pub backoff_max: Duration,
    /// How often [`BridgeNode::run`] calls [`BridgeNode::tick`].
    pub tick_interval: Duration,
    /// A hub that has just paired is allowed nothing until the owner calls
    /// [`BridgeNode::confirm_hub`]. Turn this off only where no person can
    /// compare the check number.
    pub confirm_pairing: bool,
    /// How long a new hub waits for that before it is removed again.
    pub confirm_within: Duration,
}

impl Default for NodeConfig {
    fn default() -> Self {
        Self {
            handshake_timeout: Duration::from_secs(10),
            request_timeout: Duration::from_secs(30),
            resource_interval: Duration::from_secs(30),
            models_interval: Duration::from_secs(60),
            max_concurrent_tasks: 4,
            backoff_base: Duration::from_secs(1),
            backoff_max: Duration::from_secs(60),
            tick_interval: Duration::from_secs(1),
            confirm_pairing: true,
            confirm_within: Duration::from_secs(600),
        }
    }
}

/// What the node tells its application.
#[derive(Debug, Clone, PartialEq)]
pub enum NodeEvent {
    Paired {
        hub: DeviceId,
    },
    /// The owner confirmed the pairing: what is granted applies from now on.
    Confirmed {
        hub: DeviceId,
    },
    /// The pairing was not confirmed in time and is gone.
    NotConfirmed {
        hub: DeviceId,
    },
    Connected {
        hub: DeviceId,
    },
    Disconnected {
        hub: DeviceId,
    },
    LeaseAccepted {
        task: TaskId,
        lease: LeaseId,
    },
    LeaseDeclined {
        task: TaskId,
        lease: LeaseId,
        reason: String,
    },
    /// The node stopped working on a lease without delivering a result.
    LeaseDropped {
        lease: LeaseId,
        reason: String,
    },
    TaskFinished {
        task: TaskId,
        lease: LeaseId,
    },
    ResultAcknowledged {
        lease: LeaseId,
        accepted: bool,
    },
    RequestRefused {
        capability: Capability,
        request: String,
    },
    FileReceived {
        path: PathBuf,
        size: u64,
    },
    /// The hub's owner engaged the emergency stop: every task run for that
    /// hub was stopped and its lease given back, and inference on the session
    /// was cancelled.
    Halted {
        hub: DeviceId,
        reason: String,
        leases_dropped: usize,
    },
}

pub struct BridgeNodeBuilder {
    db: Db,
    identity: DeviceIdentity,
    clock: Arc<dyn Clock>,
    config: NodeConfig,
    executor: Option<Arc<dyn TaskExecutor>>,
    inference: Option<Arc<dyn InferenceBackend>>,
    probe: Option<Arc<dyn ResourceProbe>>,
    inventory: Option<Arc<dyn NodeInventory>>,
    logs: Option<Arc<dyn LogSource>>,
}

impl BridgeNodeBuilder {
    pub fn clock(mut self, clock: Arc<dyn Clock>) -> Self {
        self.clock = clock;
        self
    }

    pub fn config(mut self, config: NodeConfig) -> Self {
        self.config = config;
        self
    }

    /// Without an executor every task offer is declined.
    pub fn executor(mut self, executor: Arc<dyn TaskExecutor>) -> Self {
        self.executor = Some(executor);
        self
    }

    pub fn inference_backend(mut self, backend: Arc<dyn InferenceBackend>) -> Self {
        self.inference = Some(backend);
        self
    }

    pub fn resource_probe(mut self, probe: Arc<dyn ResourceProbe>) -> Self {
        self.probe = Some(probe);
        self
    }

    /// When set, offers requiring a toolchain this inventory does not list
    /// are declined before the executor is even asked.
    pub fn inventory(mut self, inventory: Arc<dyn NodeInventory>) -> Self {
        self.inventory = Some(inventory);
        self
    }

    pub fn log_source(mut self, logs: Arc<dyn LogSource>) -> Self {
        self.logs = Some(logs);
        self
    }

    /// Build the node and restart executors for leases held across a restart
    /// that are still valid by the node's own clock.
    pub async fn build(self) -> BridgeResult<BridgeNode> {
        let pool = self.db.pool().clone();
        let peers = PeerRepo::new(pool.clone());
        peers.set_all_offline(PeerRole::Hub).await?;
        let (events, _) = broadcast::channel(1024);
        let inner = Arc::new_cyclic(|weak| NodeInner {
            weak: weak.clone(),
            identity: self.identity,
            clock: self.clock.clone(),
            held: HeldRepo::new(pool.clone()),
            services: Services {
                audit: AuditLog::new(pool, self.clock.clone()),
                peers,
                inference: self.inference,
                logs: self.logs,
                inference_capability: Capability::ServeInference,
                request_timeout: self.config.request_timeout,
            },
            config: self.config,
            executor: self.executor,
            probe: self.probe,
            inventory: self.inventory,
            session: Mutex::new(None),
            timers: Mutex::new(Timers::default()),
            running: Mutex::new(HashMap::new()),
            stopped: AtomicBool::new(false),
            events,
        });
        inner.drop_unconfirmed().await?;
        let now = inner.clock.now();
        for held in inner.held.list_all().await? {
            if held.outcome.is_none() && held.is_locally_valid(now) {
                inner.spawn_executor(&held, true);
            }
        }
        Ok(BridgeNode { inner })
    }
}

struct Session {
    link: Arc<Link>,
    hub: DeviceId,
    heartbeat_interval: Duration,
    heartbeat_timeout: Duration,
}

#[derive(Default)]
struct Timers {
    heartbeat_seq: u64,
    /// When each not yet acknowledged heartbeat was sent.
    heartbeat_sent: HashMap<u64, DateTime<Utc>>,
    last_heartbeat: Option<DateTime<Utc>>,
    /// Heartbeats acknowledged by the hub in this session.
    heartbeats_acked: u64,
    last_resources: Option<DateTime<Utc>>,
    last_models_check: Option<DateTime<Utc>>,
    advertised: Option<Vec<Value>>,
    reconcile_sent: Option<DateTime<Utc>>,
}

struct NodeInner {
    /// Handle to itself, for code that must outlive the current call (executor tasks).
    weak: std::sync::Weak<NodeInner>,
    identity: DeviceIdentity,
    clock: Arc<dyn Clock>,
    config: NodeConfig,
    held: HeldRepo,
    services: Services,
    executor: Option<Arc<dyn TaskExecutor>>,
    probe: Option<Arc<dyn ResourceProbe>>,
    inventory: Option<Arc<dyn NodeInventory>>,
    session: Mutex<Option<Session>>,
    timers: Mutex<Timers>,
    /// What runs, and for which hub: the emergency stop needs both without
    /// asking the database.
    running: Mutex<HashMap<LeaseId, (DeviceId, CancelHandle)>>,
    /// This side's own emergency stop, see [`BridgeNode::stop_now`].
    stopped: AtomicBool,
    events: broadcast::Sender<NodeEvent>,
}

/// Cheap to clone; all clones are the same node.
#[derive(Clone)]
pub struct BridgeNode {
    inner: Arc<NodeInner>,
}

fn due(last: Option<DateTime<Utc>>, now: DateTime<Utc>, interval: Duration) -> bool {
    last.is_none_or(|t| {
        now.signed_duration_since(t)
            >= chrono::Duration::from_std(interval).unwrap_or(chrono::Duration::MAX)
    })
}

impl BridgeNode {
    pub fn builder(db: Db, identity: DeviceIdentity) -> BridgeNodeBuilder {
        BridgeNodeBuilder {
            db,
            identity,
            clock: Arc::new(SystemClock),
            config: NodeConfig::default(),
            executor: None,
            inference: None,
            probe: None,
            inventory: None,
            logs: None,
        }
    }

    pub fn identity(&self) -> &DeviceIdentity {
        &self.inner.identity
    }

    pub fn subscribe(&self) -> broadcast::Receiver<NodeEvent> {
        self.inner.events.subscribe()
    }

    pub fn audit(&self) -> &AuditLog {
        &self.inner.services.audit
    }

    /// Hubs this node is paired with (active and revoked).
    pub async fn hubs(&self) -> BridgeResult<Vec<PeerRecord>> {
        self.inner.services.peers.list(PeerRole::Hub).await
    }

    /// Pair with the hub that issued `ticket` over a fresh connection to it,
    /// and stay connected. `grants` is what this node will allow that hub.
    /// Fails without persisting anything unless the hub holds the key named
    /// in the ticket and proves knowledge of the code on this channel.
    pub async fn pair(
        &self,
        connection: Box<dyn Connection>,
        ticket: &PairingTicket,
        grants: GrantSet,
    ) -> BridgeResult<DeviceId> {
        self.inner
            .clone()
            .connect(connection, Some((ticket, grants)))
            .await
    }

    /// Start a session with an already paired hub.
    pub async fn connect(&self, connection: Box<dyn Connection>) -> BridgeResult<DeviceId> {
        self.inner.clone().connect(connection, None).await
    }

    pub fn is_connected(&self) -> bool {
        self.inner.link().is_some()
    }

    /// Close the current session. Leased work keeps running until its local
    /// deadline.
    pub async fn disconnect(&self) {
        if let Some((link, _)) = self.inner.link() {
            link.close(Some(CloseReason::Shutdown)).await;
        }
    }

    /// This installation's own emergency stop: the session is cut, what runs
    /// for the hub is cancelled, and no session starts until
    /// [`Self::allow_again`]. Never waits.
    pub fn stop_now(&self) {
        let inner = &self.inner;
        inner.stopped.store(true, Ordering::SeqCst);
        inner.cut(None, CloseReason::Shutdown);
        for (_, (_, cancel)) in inner.running.lock().drain() {
            cancel.cancel();
        }
    }

    /// Undo [`Self::stop_now`]. Connecting is up to the caller.
    pub fn allow_again(&self) {
        self.inner.stopped.store(false, Ordering::SeqCst);
    }

    /// The owner compared the check number (see [`crate::pairing::check_number`])
    /// on both screens: from now on the hub may do what it is granted.
    /// Returns false if it was confirmed before.
    pub async fn confirm_hub(&self, hub: DeviceId) -> BridgeResult<bool> {
        let record = self.inner.hub_record(hub).await?;
        if record.status != PeerStatus::Active {
            return Err(BridgeError::Revoked);
        }
        let now = self.inner.clock.now();
        if !self.inner.services.peers.confirm(hub, now).await? {
            return Ok(false);
        }
        self.audit()
            .record(
                Some(hub),
                "pairing_confirmed",
                AuditOutcome::Allowed,
                json!({ "name": record.name, "grants": record.grants.granted() }),
            )
            .await?;
        self.inner.emit(NodeEvent::Confirmed { hub });
        // What was held back until now. If the session just ended, the next
        // one starts with both.
        if let Err(e) = self.inner.introduce().await {
            tracing::debug!(%hub, error = %e, "could not report to the hub yet");
        }
        Ok(true)
    }

    /// Remember where the hub was reached.
    pub async fn set_hub_address(&self, hub: DeviceId, address: &str) -> BridgeResult<()> {
        self.inner.hub_record(hub).await?;
        self.inner.services.peers.set_address(hub, address).await?;
        Ok(())
    }

    /// Resolves when the current session has ended (immediately if there is none).
    pub async fn session_closed(&self) {
        if let Some((link, _)) = self.inner.link() {
            link.closed().await;
        }
    }

    /// Replace what this node allows a hub. What is running under a removed
    /// grant is stopped; leases are given back.
    pub async fn set_hub_grants(&self, hub: DeviceId, grants: GrantSet) -> BridgeResult<()> {
        let before = self.inner.hub_record(hub).await?;
        self.inner.services.peers.set_grants(hub, &grants).await?;
        self.audit()
            .record(
                Some(hub),
                "grants_changed",
                AuditOutcome::Info,
                json!({ "before": before.grants.granted(), "after": grants.granted() }),
            )
            .await?;
        if let Some((link, _)) = self.inner.link().filter(|(_, h)| *h == hub) {
            if before.grants.serve_inference && !grants.serve_inference {
                link.stop_serving();
                self.inner.timers.lock().advertised = None;
                let none = Message::ModelsAdvertise { models: Vec::new() };
                if let Err(e) = link.send(none).await {
                    tracing::debug!(%hub, error = %e, "could not withdraw the model list");
                }
            } else if grants.serve_inference
                && !before.grants.serve_inference
                && let Err(e) = self.inner.advertise_models(true).await
            {
                tracing::debug!(%hub, error = %e, "could not send the model list yet");
            }
        }
        if !grants.run_tasks {
            self.inner.drop_all(hub, "run_tasks grant removed").await?;
        }
        Ok(())
    }

    /// Stop trusting a hub: the session ends, reconnects are refused, held
    /// leases are abandoned. The connection is cut first: neither a slow hub
    /// nor the database can delay that.
    pub async fn revoke_hub(&self, hub: DeviceId) -> BridgeResult<()> {
        self.inner.cut(Some(hub), CloseReason::Revoked);
        self.inner.hub_record(hub).await?;
        if !self
            .inner
            .services
            .peers
            .revoke(hub, self.inner.clock.now())
            .await?
        {
            return Ok(());
        }
        // It may have connected again before its record changed.
        self.inner.cut(Some(hub), CloseReason::Revoked);
        self.audit()
            .record(Some(hub), "device_revoked", AuditOutcome::Info, json!({}))
            .await?;
        self.inner.drop_all(hub, "hub revoked").await
    }

    /// Delete a revoked hub's record so it could be paired afresh.
    pub async fn forget_hub(&self, hub: DeviceId) -> BridgeResult<()> {
        if self.inner.hub_record(hub).await?.status != PeerStatus::Revoked {
            return Err(BridgeError::Conflict(
                "revoke the hub before forgetting it".into(),
            ));
        }
        self.inner.services.peers.forget(hub).await?;
        self.audit()
            .record(Some(hub), "device_forgotten", AuditOutcome::Info, json!({}))
            .await
    }

    /// Periodic work: enforce local lease deadlines, send heartbeats, detect
    /// a silent hub, report resources, re-advertise models on change.
    pub async fn tick(&self) -> BridgeResult<()> {
        self.inner.tick().await
    }

    /// Send a heartbeat now, regardless of the interval.
    pub async fn heartbeat_now(&self) -> BridgeResult<()> {
        self.inner.send_heartbeat().await
    }

    /// Heartbeats the hub has acknowledged in the current session (0 right
    /// after connecting). A growing number means the hub is really there.
    pub fn heartbeats_acknowledged(&self) -> u64 {
        self.inner.timers.lock().heartbeats_acked
    }

    /// Send a resource snapshot now (if a probe is configured and the grant allows).
    pub async fn report_resources(&self) -> BridgeResult<()> {
        self.inner.report_resources().await
    }

    /// Tell the hub the current model list. Call when local models change.
    pub async fn advertise_models(&self) -> BridgeResult<()> {
        self.inner.advertise_models(true).await
    }

    /// Leases this node currently holds.
    pub async fn held_leases(&self) -> BridgeResult<Vec<HeldLease>> {
        self.inner.held.list_all().await
    }

    /// Ask the hub to run a model request (the hub must grant `request_inference`).
    pub async fn infer_via_hub(
        &self,
        model: &str,
        payload: Value,
    ) -> BridgeResult<InferenceStream> {
        let (link, _) = self.inner.link().ok_or(BridgeError::Closed)?;
        self.inner.services.infer(&link, model, payload).await
    }

    /// Push a file into the root the hub granted this node.
    pub async fn send_file_to_hub(
        &self,
        local: &Path,
        remote_path: &str,
        overwrite: bool,
    ) -> BridgeResult<FileReceipt> {
        let (link, _) = self.inner.link().ok_or(BridgeError::Closed)?;
        self.inner
            .services
            .send_file(&link, local, remote_path, overwrite)
            .await
    }

    /// Stay connected: dial, run the session, and on loss reconnect with
    /// exponential backoff and jitter until `shutdown` fires. Returns an
    /// error only when retrying cannot help (revoked, unpaired, key mismatch,
    /// no common protocol version).
    pub async fn run(
        &self,
        dialer: Arc<dyn Dialer>,
        mut shutdown: CancelSignal,
    ) -> BridgeResult<()> {
        let mut backoff = Backoff::new(
            self.inner.config.backoff_base,
            self.inner.config.backoff_max,
        );
        loop {
            if shutdown.is_cancelled() {
                return Ok(());
            }
            // The session a pairing left open is kept.
            let attempt = async {
                match self.inner.link() {
                    Some((_, hub)) => Ok(hub),
                    None => self.connect(dialer.dial().await?).await,
                }
            };
            match attempt.await {
                Ok(_) => {
                    backoff.reset();
                    while let Some((link, _)) = self.inner.link() {
                        tokio::select! {
                            _ = shutdown.cancelled() => {
                                self.disconnect().await;
                                return Ok(());
                            }
                            _ = link.closed() => break,
                            _ = tokio::time::sleep(self.inner.config.tick_interval) => {
                                if let Err(e) = self.tick().await {
                                    tracing::error!(error = %e, "bridge node maintenance failed");
                                }
                            }
                        }
                    }
                }
                Err(
                    e @ (BridgeError::Revoked
                    | BridgeError::UnknownDevice
                    | BridgeError::Rejected(_)
                    | BridgeError::Pairing(_)
                    | BridgeError::PeerKeyMismatch
                    | BridgeError::VersionMismatch { .. }),
                ) => return Err(e),
                Err(e) => {
                    tracing::info!(error = %e, attempt = backoff.attempt(), "bridge hub not reachable")
                }
            }
            let delay = backoff.next_delay();
            tokio::select! {
                _ = shutdown.cancelled() => return Ok(()),
                _ = tokio::time::sleep(delay) => {}
            }
            // Offline too, leases must not outlive their local deadline.
            if let Err(e) = self.tick().await {
                tracing::error!(error = %e, "bridge node maintenance failed");
            }
        }
    }
}

impl NodeInner {
    fn emit(&self, event: NodeEvent) {
        if self.events.send(event).is_err() {
            tracing::trace!("no node event subscribers");
        }
    }

    /// The live session's link and hub, if connected.
    fn link(&self) -> Option<(Arc<Link>, DeviceId)> {
        self.session
            .lock()
            .as_ref()
            .filter(|s| !s.link.is_closed())
            .map(|s| (s.link.clone(), s.hub))
    }

    /// End the session now, if there is one (with `hub`, when given).
    fn cut(&self, hub: Option<DeviceId>, reason: CloseReason) {
        let link = self
            .session
            .lock()
            .as_ref()
            .filter(|s| hub.is_none_or(|hub| s.hub == hub))
            .map(|s| s.link.clone());
        if let Some(link) = link {
            link.cut(reason);
        }
    }

    /// Remove hubs whose pairing nobody confirmed in time.
    async fn drop_unconfirmed(&self) -> BridgeResult<()> {
        let window =
            chrono::Duration::from_std(self.config.confirm_within).unwrap_or(chrono::Duration::MAX);
        let Some(before) = self.clock.now().checked_sub_signed(window) else {
            return Ok(());
        };
        let peers = &self.services.peers;
        for hub in peers.unconfirmed_since(PeerRole::Hub, before).await? {
            if !peers.forget_unconfirmed(hub).await? {
                continue;
            }
            self.cut(Some(hub), CloseReason::Revoked);
            self.services
                .audit
                .record(
                    Some(hub),
                    "pairing_not_confirmed",
                    AuditOutcome::Denied,
                    json!({}),
                )
                .await?;
            self.emit(NodeEvent::NotConfirmed { hub });
        }
        Ok(())
    }

    /// What a hub is sent as soon as it is allowed to have it.
    async fn introduce(&self) -> BridgeResult<()> {
        self.advertise_models(true).await?;
        self.report_resources().await
    }

    async fn hub_record(&self, hub: DeviceId) -> BridgeResult<PeerRecord> {
        match self.services.peers.get(hub).await? {
            Some(record) if record.role == PeerRole::Hub => Ok(record),
            _ => Err(BridgeError::not_found("bridge hub", hub)),
        }
    }

    async fn connect(
        self: Arc<Self>,
        connection: Box<dyn Connection>,
        pairing: Option<(&PairingTicket, GrantSet)>,
    ) -> BridgeResult<DeviceId> {
        if self.stopped.load(Ordering::SeqCst) {
            return Err(BridgeError::Halted);
        }
        let hub_key = connection.peer_key();
        let binding = connection.channel_binding();
        let remote = connection.remote_description();
        let known = self.services.peers.get_by_key(&hub_key).await?;
        let request = match (&known, &pairing) {
            (Some(record), _) if record.status == PeerStatus::Revoked => {
                return Err(BridgeError::Revoked);
            }
            (Some(record), _) if record.role != PeerRole::Hub => {
                return Err(BridgeError::Rejected(
                    "this key is registered as a node, not a hub".into(),
                ));
            }
            (Some(_), _) => None,
            (None, None) => return Err(BridgeError::UnknownDevice),
            (None, Some((ticket, _))) => {
                // The transport proved the peer owns `hub_key`; the ticket says which key the hub has.
                if ticket.hub_key != hub_key {
                    self.services
                        .audit
                        .record(None, "pairing_failed", AuditOutcome::Denied, json!({ "reason": "hub key does not match ticket", "remote": remote, "key": hub_key.fingerprint() }))
                        .await?;
                    return Err(BridgeError::PeerKeyMismatch);
                }
                Some(PairingRequest {
                    code_id: ticket.code_id.clone(),
                    proof: ticket.node_proof(
                        &binding,
                        &self.identity.public_key,
                        self.identity.device_id,
                    )?,
                })
            }
        };

        let (mut sink, mut source) = connection.split();
        let hello = Message::Hello(Hello {
            min_version: PROTOCOL_MIN,
            max_version: PROTOCOL_MAX,
            device_id: self.identity.device_id,
            device_name: self.identity.name.clone(),
            pairing: request,
        });
        sink.send(&hello.encode()?).await?;
        let frame = match tokio::time::timeout(self.config.handshake_timeout, source.recv()).await {
            Ok(Ok(Some(frame))) => frame,
            Ok(Ok(None)) => return Err(BridgeError::Closed),
            Ok(Err(e)) => return Err(e),
            Err(_) => {
                sink.close().await;
                return Err(BridgeError::Timeout("hello acknowledgement"));
            }
        };
        let ack = match Message::decode(&frame)? {
            Message::HelloAck(ack) => ack,
            Message::Reject { reason, detail } => {
                sink.close().await;
                let detail: String = detail.chars().take(200).collect();
                // The hub (proven by the transport to be the paired one) no
                // longer accepts this device: its leases here are void.
                if let (RejectReason::Revoked | RejectReason::UnknownDevice, Some(record)) =
                    (reason, &known)
                {
                    self.drop_all(record.device_id, "revoked by the hub")
                        .await?;
                }
                return Err(match reason {
                    RejectReason::Revoked => BridgeError::Revoked,
                    RejectReason::UnknownDevice => BridgeError::UnknownDevice,
                    RejectReason::PairingFailed => BridgeError::Rejected("pairing failed".into()),
                    RejectReason::VersionMismatch => BridgeError::VersionMismatch {
                        ours_min: PROTOCOL_MIN,
                        ours_max: PROTOCOL_MAX,
                        theirs_min: 0,
                        theirs_max: 0,
                    },
                    RejectReason::IdentityMismatch | RejectReason::Malformed => {
                        BridgeError::Rejected(detail)
                    }
                });
            }
            other => {
                sink.close().await;
                return Err(BridgeError::Protocol(format!(
                    "expected hello_ack, got {}",
                    other.name()
                )));
            }
        };
        if !(PROTOCOL_MIN..=PROTOCOL_MAX).contains(&ack.version) {
            sink.close().await;
            return Err(BridgeError::Protocol(format!(
                "hub chose unsupported version {}",
                ack.version
            )));
        }

        let hub = match (known, pairing) {
            (Some(record), _) => {
                if record.device_id != ack.device_id {
                    sink.close().await;
                    return Err(BridgeError::Rejected(
                        "hub device id does not match its pinned key".into(),
                    ));
                }
                record
            }
            (None, Some((ticket, grants))) => {
                let confirmed = ack
                    .pairing_confirm
                    .as_deref()
                    .ok_or(BridgeError::Pairing(PairingFailure::BadProof))
                    .and_then(|confirm| {
                        ticket.verify_hub_confirm(
                            confirm,
                            &binding,
                            &self.identity.public_key,
                            ack.device_id,
                        )
                    });
                if let Err(e) = confirmed {
                    sink.close().await;
                    self.services
                        .audit
                        .record(None, "pairing_failed", AuditOutcome::Denied, json!({ "reason": "hub did not prove knowledge of the code", "remote": remote }))
                        .await?;
                    return Err(e);
                }
                let now = self.clock.now();
                let record = PeerRecord {
                    device_id: ack.device_id,
                    public_key: hub_key,
                    name: ack
                        .device_name
                        .chars()
                        .filter(|c| !c.is_control())
                        .take(64)
                        .collect(),
                    role: PeerRole::Hub,
                    status: PeerStatus::Active,
                    grants,
                    online: false,
                    paired_at: now,
                    confirmed_at: (!self.config.confirm_pairing).then_some(now),
                    address: None,
                    revoked_at: None,
                    last_seen_at: None,
                    models: Vec::new(),
                    resources: None,
                    resources_at: None,
                };
                self.services.peers.insert(&record).await?;
                self.services
                    .audit
                    .record(
                        Some(record.device_id),
                        "pairing_succeeded",
                        AuditOutcome::Allowed,
                        json!({ "name": record.name, "key": hub_key.fingerprint(), "grants": record.grants.granted(), "remote": remote }),
                    )
                    .await?;
                self.emit(NodeEvent::Paired {
                    hub: record.device_id,
                });
                record
            }
            (None, None) => return Err(BridgeError::UnknownDevice),
        };

        let now = self.clock.now();
        let handler: Arc<dyn LinkHandler> = self.clone();
        // The session is registered under the same lock the reader takes
        // before handling a message, so nothing the hub sends right after its
        // acknowledgement can arrive "before" the session exists.
        let (link, previous) = {
            let mut session = self.session.lock();
            let link = Link::start(
                LinkParams {
                    peer: hub.device_id,
                    peer_name: hub.name.clone(),
                    session_id: ack.session_id,
                    version: ack.version,
                    clock: self.clock.clone(),
                    send_timeout: self.config.request_timeout,
                },
                sink,
                source,
                handler,
            );
            let previous = session.replace(Session {
                link: link.clone(),
                hub: hub.device_id,
                heartbeat_interval: Duration::from_millis(ack.heartbeat_interval_ms.max(1)),
                heartbeat_timeout: Duration::from_millis(ack.heartbeat_timeout_ms.max(1)),
            });
            (link, previous)
        };
        if let Some(previous) = previous {
            previous.link.cut(CloseReason::Replaced);
        }
        // The owner may have removed the hub or stopped everything between the
        // checks above and the session being on record.
        let still = self.services.peers.get(hub.device_id).await;
        let admitted = matches!(&still, Ok(Some(r)) if r.status == PeerStatus::Active && r.public_key == hub_key);
        if !admitted || self.stopped.load(Ordering::SeqCst) {
            link.cut(if admitted {
                CloseReason::Shutdown
            } else {
                CloseReason::Revoked
            });
            still?;
            return Err(if admitted {
                BridgeError::Halted
            } else {
                BridgeError::Revoked
            });
        }
        *self.timers.lock() = Timers {
            last_heartbeat: Some(now),
            reconcile_sent: Some(now),
            ..Timers::default()
        };
        self.services
            .peers
            .set_online(hub.device_id, true, now)
            .await?;
        self.services
            .audit
            .record(
                Some(hub.device_id),
                "session_started",
                AuditOutcome::Allowed,
                json!({ "remote": remote, "version": ack.version }),
            )
            .await?;

        // Tell the hub what we hold before anything else happens on the session.
        let held = self
            .held
            .list(hub.device_id)
            .await?
            .into_iter()
            .map(|h| HeldLeaseInfo {
                lease_id: h.lease_id,
                task_id: h.task_id,
                fencing_token: h.fencing_token,
            })
            .collect();
        link.send(Message::Reconcile { held }).await?;
        self.introduce().await?;
        self.emit(NodeEvent::Connected { hub: hub.device_id });
        Ok(hub.device_id)
    }

    fn spawn_executor(self: &Arc<Self>, held: &HeldLease, resumed: bool) {
        let Some(executor) = self.executor.clone() else {
            return;
        };
        let (cancel, signal) = CancelHandle::new();
        {
            let mut running = self.running.lock();
            if running.contains_key(&held.lease_id) {
                return;
            }
            running.insert(held.lease_id, (held.hub_device_id, cancel));
        }
        let task = LeasedTask {
            lease_id: held.lease_id,
            task_id: held.task_id,
            fencing_token: held.fencing_token,
            requirements: held.requirements.clone(),
            payload: held.payload.clone(),
            resumed,
        };
        let sink: Arc<dyn TaskUpdateSink> = self.clone();
        let context = TaskContext::new(held.lease_id, held.fencing_token, sink, signal);
        let node = self.clone();
        let (lease_id, task_id) = (held.lease_id, held.task_id);
        tokio::spawn(async move {
            // A second task so that a panicking executor becomes a failed
            // outcome instead of a lease that silently never finishes.
            let work = tokio::spawn(async move { executor.execute(task, context).await });
            let outcome = match work.await {
                Ok(outcome) => outcome,
                Err(e) => TaskOutcome::failed(format!("executor crashed: {e}")),
            };
            if let Err(e) = node.task_finished(lease_id, task_id, outcome).await {
                tracing::error!(%lease_id, error = %e, "could not record a finished bridge task");
            }
        });
    }

    async fn task_finished(
        &self,
        lease_id: LeaseId,
        task_id: TaskId,
        outcome: TaskOutcome,
    ) -> BridgeResult<()> {
        if self.running.lock().remove(&lease_id).is_none() {
            // The lease was revoked or expired while the executor was winding down.
            tracing::info!(%lease_id, "discarding the outcome of a lease this node no longer holds");
            return Ok(());
        }
        if !self
            .held
            .finish(lease_id, &outcome, self.clock.now())
            .await?
        {
            return Ok(());
        }
        self.emit(NodeEvent::TaskFinished {
            task: task_id,
            lease: lease_id,
        });
        self.send_result(lease_id).await
    }

    /// Deliver a stored result if connected; otherwise it waits for the next reconcile.
    async fn send_result(&self, lease_id: LeaseId) -> BridgeResult<()> {
        let Some((link, hub)) = self.link() else {
            return Ok(());
        };
        let Some(held) = self.held.get(lease_id).await? else {
            return Ok(());
        };
        let (Some(outcome), true) = (held.outcome, held.hub_device_id == hub) else {
            return Ok(());
        };
        let message = Message::TaskResult {
            lease_id,
            task_id: held.task_id,
            fencing_token: held.fencing_token,
            outcome,
        };
        if let Err(e) = link.send(message).await {
            tracing::debug!(%lease_id, error = %e, "result not delivered yet; it will be re-sent after reconnecting");
        }
        Ok(())
    }

    /// Stop working on a lease and forget it.
    async fn drop_lease(&self, lease_id: LeaseId, reason: &str) -> BridgeResult<()> {
        if let Some((_, cancel)) = self.running.lock().remove(&lease_id) {
            cancel.cancel();
        }
        let Some(held) = self.held.get(lease_id).await? else {
            return Ok(());
        };
        self.held.delete(lease_id).await?;
        self.services
            .audit
            .record(
                Some(held.hub_device_id),
                "lease_dropped",
                AuditOutcome::Info,
                json!({ "task_id": held.task_id, "lease_id": lease_id, "fencing_token": held.fencing_token, "reason": reason }),
            )
            .await?;
        self.emit(NodeEvent::LeaseDropped {
            lease: lease_id,
            reason: reason.to_string(),
        });
        Ok(())
    }

    async fn drop_all(&self, hub: DeviceId, reason: &str) -> BridgeResult<()> {
        let link = self.link().filter(|(_, h)| *h == hub).map(|(l, _)| l);
        for held in self.held.list(hub).await? {
            self.drop_lease(held.lease_id, reason).await?;
            if let Some(link) = &link
                && let Err(e) = link
                    .send(Message::LeaseRelease {
                        lease_id: held.lease_id,
                        reason: reason.to_string(),
                    })
                    .await
            {
                tracing::debug!(error = %e, "lease release not delivered; the hub will expire or reconcile it");
            }
        }
        Ok(())
    }

    async fn decline(
        &self,
        link: &Arc<Link>,
        offer: &LeaseOffer,
        reason: String,
    ) -> BridgeResult<()> {
        self.emit(NodeEvent::LeaseDeclined {
            task: offer.task_id,
            lease: offer.lease_id,
            reason: reason.clone(),
        });
        link.send(Message::LeaseDecline {
            lease_id: offer.lease_id,
            reason,
        })
        .await
    }

    async fn on_offer(self: &Arc<Self>, link: &Arc<Link>, offer: LeaseOffer) -> BridgeResult<()> {
        if !self
            .services
            .check(link, Capability::RunTasks, "lease_offer")
            .await?
        {
            self.emit(NodeEvent::RequestRefused {
                capability: Capability::RunTasks,
                request: "lease_offer".into(),
            });
            return self
                .decline(
                    link,
                    &offer,
                    format!(
                        "refused: capability {} is not granted",
                        Capability::RunTasks
                    ),
                )
                .await;
        }
        // An offer repeated after a reconnect: we already hold it.
        if self.held.get(offer.lease_id).await?.is_some() {
            return link
                .send(Message::LeaseAccept {
                    lease_id: offer.lease_id,
                })
                .await;
        }
        let Some(executor) = &self.executor else {
            return self
                .decline(link, &offer, "this node has no task executor".into())
                .await;
        };
        if self.running.lock().len() >= self.config.max_concurrent_tasks {
            return self
                .decline(link, &offer, "busy: task capacity reached".into())
                .await;
        }
        if let Some(inventory) = &self.inventory {
            let installed = inventory.toolchains();
            if let Some(missing) = offer
                .requirements
                .toolchains
                .iter()
                .find(|t| !installed.contains(t))
            {
                return self
                    .decline(
                        link,
                        &offer,
                        format!("toolchain {missing} is not installed"),
                    )
                    .await;
            }
        }
        if let Err(reason) = executor.can_accept(&offer).await {
            return self
                .decline(link, &offer, reason.chars().take(500).collect())
                .await;
        }
        let held = HeldLease::from_offer(&offer, link.peer, self.clock.now());
        // Persist before promising: a crash after the accept must not lose the lease.
        self.held.insert(&held).await?;
        self.services
            .audit
            .record(
                Some(link.peer),
                "lease_accepted",
                AuditOutcome::Allowed,
                json!({ "task_id": offer.task_id, "lease_id": offer.lease_id, "fencing_token": offer.fencing_token }),
            )
            .await?;
        link.send(Message::LeaseAccept {
            lease_id: offer.lease_id,
        })
        .await?;
        self.emit(NodeEvent::LeaseAccepted {
            task: offer.task_id,
            lease: offer.lease_id,
        });
        self.spawn_executor(&held, false);
        Ok(())
    }

    async fn on_reconcile_ack(
        self: &Arc<Self>,
        link: &Arc<Link>,
        confirmed: Vec<LeaseId>,
        revoked: Vec<LeaseId>,
    ) -> BridgeResult<()> {
        let sent = self
            .timers
            .lock()
            .reconcile_sent
            .unwrap_or_else(|| self.clock.now());
        for held in self.held.list(link.peer).await? {
            if revoked.contains(&held.lease_id) || !confirmed.contains(&held.lease_id) {
                self.drop_lease(held.lease_id, "not confirmed by the hub")
                    .await?;
                continue;
            }
            self.held
                .set_deadline(
                    held.lease_id,
                    held.ttl_ms.map(|ttl| add_ms(sent, ttl)),
                    self.clock.now(),
                )
                .await?;
            if held.outcome.is_some() {
                self.send_result(held.lease_id).await?;
            } else {
                // No-op when the executor is already running.
                self.spawn_executor(&held, true);
            }
        }
        Ok(())
    }

    async fn send_heartbeat(&self) -> BridgeResult<()> {
        let Some((link, hub)) = self.link() else {
            return Ok(());
        };
        let now = self.clock.now();
        // Only leases still being worked on are renewed.
        let leases: Vec<LeaseId> = self
            .held
            .list(hub)
            .await?
            .into_iter()
            .filter(|h| h.outcome.is_none())
            .map(|h| h.lease_id)
            .collect();
        let seq = {
            let mut timers = self.timers.lock();
            timers.heartbeat_seq += 1;
            timers.last_heartbeat = Some(now);
            let seq = timers.heartbeat_seq;
            timers.heartbeat_sent.insert(seq, now);
            if timers.heartbeat_sent.len() > MAX_PENDING_HEARTBEATS {
                let oldest = seq.saturating_sub(MAX_PENDING_HEARTBEATS as u64);
                timers.heartbeat_sent.retain(|s, _| *s > oldest);
            }
            seq
        };
        link.send(Message::Heartbeat { seq, leases }).await
    }

    async fn report_resources(&self) -> BridgeResult<()> {
        let (Some(probe), Some((link, hub))) = (&self.probe, self.link()) else {
            return Ok(());
        };
        self.timers.lock().last_resources = Some(self.clock.now());
        if !self.services.grants(hub).await?.report_resources {
            return Ok(());
        }
        let snapshot = probe.snapshot().await?;
        link.send(Message::ResourceReport {
            snapshot: Box::new(snapshot),
        })
        .await
    }

    async fn advertise_models(&self, force: bool) -> BridgeResult<()> {
        let (Some(backend), Some((link, hub))) = (&self.services.inference, self.link()) else {
            return Ok(());
        };
        self.timers.lock().last_models_check = Some(self.clock.now());
        if !self.services.grants(hub).await?.serve_inference {
            return Ok(());
        }
        let models = backend.models().await;
        if !force && self.timers.lock().advertised.as_ref() == Some(&models) {
            return Ok(());
        }
        self.timers.lock().advertised = Some(models.clone());
        link.send(Message::ModelsAdvertise { models }).await
    }

    async fn tick(&self) -> BridgeResult<()> {
        self.drop_unconfirmed().await?;
        let now = self.clock.now();
        // Self-fencing: a lease past its local deadline is not worked on any more.
        for held in self.held.list_all().await? {
            if held.outcome.is_none() && !held.is_locally_valid(now) {
                self.drop_lease(held.lease_id, "lease expired locally")
                    .await?;
                if let Some((link, _)) = self.link().filter(|(_, hub)| *hub == held.hub_device_id) {
                    let release = Message::LeaseRelease {
                        lease_id: held.lease_id,
                        reason: "expired on the node".into(),
                    };
                    if let Err(e) = link.send(release).await {
                        tracing::debug!(error = %e, "lease release not delivered");
                    }
                }
            }
        }
        let Some((link, heartbeat_interval, heartbeat_timeout)) = self
            .session
            .lock()
            .as_ref()
            .filter(|s| !s.link.is_closed())
            .map(|s| (s.link.clone(), s.heartbeat_interval, s.heartbeat_timeout))
        else {
            return Ok(());
        };
        let silence =
            chrono::Duration::from_std(heartbeat_timeout).unwrap_or(chrono::Duration::MAX);
        if now.signed_duration_since(link.last_seen()) > silence {
            self.services
                .audit
                .record(
                    Some(link.peer),
                    "session_timed_out",
                    AuditOutcome::Info,
                    json!({ "last_seen": link.last_seen() }),
                )
                .await?;
            // It is not answering, so there is no point in waiting for it.
            link.cut(CloseReason::Timeout);
            return Ok(());
        }
        let (heartbeat, resources, models) = {
            let timers = self.timers.lock();
            (
                due(timers.last_heartbeat, now, heartbeat_interval),
                due(timers.last_resources, now, self.config.resource_interval),
                due(timers.last_models_check, now, self.config.models_interval),
            )
        };
        if heartbeat {
            self.send_heartbeat().await?;
        }
        if resources {
            self.report_resources().await?;
        }
        if models {
            self.advertise_models(false).await?;
        }
        Ok(())
    }
}

#[async_trait]
impl TaskUpdateSink for NodeInner {
    async fn emit(&self, lease_id: LeaseId, fencing_token: u64, seq: u64, update: TaskUpdate) {
        // Updates are best-effort; while offline they are dropped.
        if let Some((link, _)) = self.link()
            && let Err(e) = link
                .send(Message::TaskEvent {
                    lease_id,
                    fencing_token,
                    seq,
                    update,
                })
                .await
        {
            tracing::debug!(%lease_id, error = %e, "task update not delivered");
        }
    }
}

#[async_trait]
impl LinkHandler for NodeInner {
    async fn on_message(&self, link: &Arc<Link>, message: Message) -> BridgeResult<()> {
        // Only messages of the current session count.
        let Some(this) = self.current(link) else {
            return Ok(());
        };
        let message = match self.services.handle_common(link, message).await? {
            CommonOutcome::NotCommon(message) => message,
            CommonOutcome::Handled | CommonOutcome::InferenceCompleted { .. } => return Ok(()),
            CommonOutcome::Goodbye(reason) => {
                tracing::info!(hub = %link.peer, ?reason, "hub closed the bridge session");
                let why = match reason {
                    CloseReason::Revoked => Some("revoked by the hub"),
                    CloseReason::SwitchedOff => Some("the hub was switched off"),
                    _ => None,
                };
                if let Some(why) = why {
                    self.drop_all(link.peer, why).await?;
                }
                return Ok(());
            }
            CommonOutcome::Refused { capability, what } => {
                self.emit(NodeEvent::RequestRefused {
                    capability,
                    request: what.to_string(),
                });
                return Ok(());
            }
            CommonOutcome::FileReceived { path, size } => {
                self.emit(NodeEvent::FileReceived { path, size });
                return Ok(());
            }
        };
        match message {
            Message::HeartbeatAck {
                seq,
                renewed,
                revoked,
            } => {
                let sent = {
                    let mut timers = self.timers.lock();
                    timers.heartbeats_acked += 1;
                    timers.heartbeat_sent.remove(&seq)
                };
                if let Some(sent) = sent {
                    for lease_id in renewed {
                        if let Some(held) = self.held.get(lease_id).await? {
                            self.held
                                .set_deadline(
                                    lease_id,
                                    held.ttl_ms.map(|ttl| add_ms(sent, ttl)),
                                    self.clock.now(),
                                )
                                .await?;
                        }
                    }
                }
                for lease_id in revoked {
                    self.drop_lease(lease_id, "revoked by the hub").await?;
                }
                Ok(())
            }
            Message::ReconcileAck { confirmed, revoked } => {
                this.on_reconcile_ack(link, confirmed, revoked).await
            }
            Message::LeaseOffer(offer) => this.on_offer(link, offer).await,
            Message::ModelsRequest => self.advertise_models(true).await,
            Message::Halt { reason } => self.on_halt(link, reason).await,
            Message::LeaseRevoke { lease_id, reason } => {
                let reason = match reason {
                    RevokeReason::Expired => "expired on the hub",
                    RevokeReason::Superseded => "superseded by a newer lease",
                    RevokeReason::Cancelled => "task cancelled",
                    RevokeReason::Reassigned => "reassigned by the hub",
                    RevokeReason::NotAuthorised => "no longer authorised",
                };
                self.drop_lease(lease_id, reason).await
            }
            Message::ResultAck {
                lease_id,
                accepted,
                reason,
            } => {
                if let Some(held) = self.held.get(lease_id).await? {
                    self.held.delete(lease_id).await?;
                    if !accepted {
                        self.services
                            .audit
                            .record(
                                Some(link.peer),
                                "lease_rejected",
                                AuditOutcome::Denied,
                                json!({ "task_id": held.task_id, "lease_id": lease_id, "fencing_token": held.fencing_token, "reason": reason }),
                            )
                            .await?;
                    }
                    self.emit(NodeEvent::ResultAcknowledged {
                        lease: lease_id,
                        accepted,
                    });
                }
                Ok(())
            }
            other => Err(BridgeError::Protocol(format!(
                "unexpected {} from a hub",
                other.name()
            ))),
        }
    }

    async fn on_closed(&self, link: &Arc<Link>) {
        let ended = {
            let mut session = self.session.lock();
            if session
                .as_ref()
                .is_some_and(|s| s.link.session_id == link.session_id)
            {
                session.take().map(|s| s.hub)
            } else {
                None
            }
        };
        let Some(hub) = ended else { return };
        let recorded = async {
            self.services
                .peers
                .set_online(hub, false, self.clock.now())
                .await?;
            self.services
                .audit
                .record(
                    Some(hub),
                    "session_ended",
                    AuditOutcome::Info,
                    json!({ "name": link.peer_name }),
                )
                .await
        };
        if let Err(e) = recorded.await {
            tracing::error!(%hub, error = %e, "could not record the end of a bridge session");
        }
        self.emit(NodeEvent::Disconnected { hub });
    }
}

impl NodeInner {
    /// The hub's emergency stop: stop all work for it, give the leases back
    /// (with any result not yet delivered), and stop inference on the session.
    async fn on_halt(&self, link: &Arc<Link>, reason: String) -> BridgeResult<()> {
        let reason: String = reason
            .chars()
            .filter(|c| !c.is_control())
            .take(200)
            .collect();
        let hub = link.peer;
        // Stop and confirm first: none of this needs the database.
        self.running.lock().retain(|_, (owner, cancel)| {
            if *owner == hub {
                cancel.cancel();
            }
            *owner != hub
        });
        let inference_stopped = link.stop_inference("stopped: emergency stop on the hub");
        if link.version >= HALT_ACK_VERSION {
            link.send(Message::HaltAck).await?;
        }
        let leases_dropped = self.held.list(hub).await?.len();
        self.drop_all(hub, "emergency stop on the hub").await?;
        self.services
            .audit
            .record(
                Some(hub),
                "halt_received",
                AuditOutcome::Info,
                json!({ "reason": reason, "leases_dropped": leases_dropped, "inference_stopped": inference_stopped }),
            )
            .await?;
        self.emit(NodeEvent::Halted {
            hub,
            reason,
            leases_dropped,
        });
        Ok(())
    }

    /// `Arc<Self>` for the session `link` belongs to, if it is the current one.
    fn current(&self, link: &Arc<Link>) -> Option<Arc<Self>> {
        let session = self.session.lock();
        let _ = session
            .as_ref()
            .filter(|s| s.link.session_id == link.session_id)?;
        self.weak.upgrade()
    }
}
