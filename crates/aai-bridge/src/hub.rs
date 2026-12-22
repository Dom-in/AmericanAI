//! The hub: the installation that owns the organisation database.
//!
//! It keeps the device registry, pairs new nodes, holds one session per
//! online node, leases tasks, routes inference, and stores what nodes report
//! about themselves. It never dials out: nodes connect to it.

use crate::app::{InferenceBackend, LogSource};
use crate::audit::{AuditLog, AuditOutcome};
use crate::clock::{Clock, SystemClock};
use crate::error::{BridgeError, BridgeResult, PairingFailure};
use crate::files::FileReceipt;
use crate::grants::{Capability, GrantSet};
use crate::identity::DeviceIdentity;
use crate::lease::{BridgeTask, Lease, LeaseRepo, LeaseState, ResultDecision, TaskSpec};
use crate::link::{
    CommonOutcome, HaltAnswer, InferenceStream, Link, LinkHandler, LinkParams, Services,
};
use crate::pairing::{PairingConfig, PairingManager, PairingTicket};
use crate::peers::{PeerRecord, PeerRepo, PeerRole, PeerStatus};
use crate::protocol::{
    CloseReason, HALT_VERSION, HeldLeaseInfo, Hello, HelloAck, LeaseId, LeaseOffer,
    MODELS_REQUEST_VERSION, Message, PROTOCOL_MAX, PROTOCOL_MIN, RejectReason, Requirements,
    RevokeReason, TaskOutcome, TaskUpdate, negotiate,
};
use crate::resources::{ResourceSnapshot, check_requirements};
use crate::transport::{Connection, FrameSink, Listener};
use aai_core::id::{DeviceId, TaskId};
use aai_core::{Event, EventBus, EventKind};
use aai_storage::{Db, EventLog};
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use parking_lot::Mutex;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tokio::sync::{Semaphore, broadcast};
use uuid::Uuid;

/// Models a node may advertise; more is treated as a protocol violation.
const MAX_ADVERTISED_MODELS: usize = 1024;
/// Connections whose device has not said yet who it is.
const MAX_ADMITTING: usize = 32;
/// Pending tasks considered per dispatch round.
const DISPATCH_BATCH: u32 = 64;

#[derive(Debug, Clone)]
pub struct HubConfig {
    /// How often nodes are told to send heartbeats.
    pub heartbeat_interval: Duration,
    /// Silence after which a node is considered gone.
    pub heartbeat_timeout: Duration,
    /// Time allowed for the `Hello` to arrive after the transport handshake.
    pub handshake_timeout: Duration,
    /// Time allowed for a peer to answer a request or drain our send queue.
    pub request_timeout: Duration,
    /// Time each device has to confirm the emergency stop.
    pub halt_timeout: Duration,
    pub pairing: PairingConfig,
    /// Resource snapshots kept per device.
    pub resource_history: u32,
    /// A device that has just paired is allowed nothing until the owner calls
    /// [`BridgeHub::confirm_device`]. Turn this off only where no person can
    /// compare the check number.
    pub confirm_pairing: bool,
    /// How long a new device waits for that before it is removed again.
    pub confirm_within: Duration,
}

/// Rows a stranger on the network can add to the audit trail per minute; the
/// rest is only counted.
const STRANGER_ROWS_PER_MINUTE: u32 = 20;

impl Default for HubConfig {
    fn default() -> Self {
        Self {
            heartbeat_interval: Duration::from_secs(10),
            heartbeat_timeout: Duration::from_secs(35),
            handshake_timeout: Duration::from_secs(10),
            request_timeout: Duration::from_secs(30),
            halt_timeout: Duration::from_secs(10),
            pairing: PairingConfig::default(),
            resource_history: 60,
            confirm_pairing: true,
            confirm_within: Duration::from_secs(600),
        }
    }
}

/// What the hub tells its application. Delivered on a bounded broadcast
/// channel: a lagging subscriber misses events and must re-read state from
/// the hub's query methods (the database is the source of truth).
#[derive(Debug, Clone, PartialEq)]
pub enum HubEvent {
    DevicePaired {
        device: DeviceId,
        name: String,
    },
    /// The owner confirmed a new device: what is granted applies from now on.
    DeviceConfirmed {
        device: DeviceId,
    },
    DeviceOnline {
        device: DeviceId,
    },
    DeviceOffline {
        device: DeviceId,
    },
    DeviceRevoked {
        device: DeviceId,
    },
    GrantsChanged {
        device: DeviceId,
    },
    LeaseGranted {
        task: TaskId,
        lease: LeaseId,
        device: DeviceId,
        fencing_token: u64,
    },
    LeaseAccepted {
        task: TaskId,
        lease: LeaseId,
        device: DeviceId,
    },
    LeaseDeclined {
        task: TaskId,
        lease: LeaseId,
        device: DeviceId,
        reason: String,
    },
    /// The lease ended without a result; the task is pending again.
    LeaseEnded {
        task: TaskId,
        lease: LeaseId,
        device: DeviceId,
        state: LeaseState,
    },
    TaskUpdate {
        task: TaskId,
        lease: LeaseId,
        device: DeviceId,
        update: TaskUpdate,
    },
    TaskFinished {
        task: TaskId,
        lease: LeaseId,
        device: DeviceId,
        outcome: TaskOutcome,
    },
    /// A result arrived under a lease that is no longer current and was discarded.
    ResultRejected {
        task: TaskId,
        lease: LeaseId,
        device: DeviceId,
        reason: String,
    },
    TaskCancelled {
        task: TaskId,
    },
    ModelsChanged {
        device: DeviceId,
        models: Vec<Value>,
    },
    ResourcesUpdated {
        device: DeviceId,
    },
    FileReceived {
        device: DeviceId,
        path: PathBuf,
        size: u64,
    },
    RequestRefused {
        device: DeviceId,
        capability: Capability,
        request: String,
    },
    InferenceCompleted {
        device: DeviceId,
        model: String,
        usage: Option<Value>,
        error: Option<String>,
    },
    /// The emergency stop was engaged: see [`BridgeHub::halt`].
    Halted {
        reason: String,
        report: HaltReport,
    },
    /// The emergency stop was released: see [`BridgeHub::resume`].
    Resumed,
}

/// What engaging the emergency stop did on the Bridge.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HaltReport {
    /// Live leases taken back from devices (their tasks are pending again).
    pub leases_revoked: usize,
    /// Leases still on record because the database failed. Their devices were
    /// told to stop; the next sweep takes them back.
    pub leases_left: usize,
    /// Connected devices sent a [`Message::Halt`] (protocol version 2 and later).
    pub devices_told: usize,
    /// Connected devices on protocol version 1. They are stopped through the
    /// lease revocations and inference cancellations alone.
    pub devices_without_halt: usize,
    /// Inference requests stopped, in either direction.
    pub inference_stopped: usize,
    /// Devices that may still be working: connected ones that did not confirm
    /// the stop in time, and offline ones that held work. An offline device
    /// is stopped when it connects.
    pub unconfirmed: Vec<UnconfirmedDevice>,
    /// What could not be read or written. The stop holds all the same;
    /// calling [`BridgeHub::halt`] again repeats the sweep.
    pub not_recorded: Vec<String>,
}

impl HaltReport {
    fn not_recorded(&mut self, what: &str, error: &BridgeError) {
        tracing::error!(%error, what, "emergency stop: part of it could not be recorded");
        self.not_recorded.push(format!("{what}: {error}"));
    }
}

/// A device that did not confirm the emergency stop.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnconfirmedDevice {
    pub device: DeviceId,
    pub name: String,
    pub why: WhyUnconfirmed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WhyUnconfirmed {
    /// Not connected, and it held work for this hub.
    Offline,
    /// The stop could not be sent: it is not reading, or went away.
    NotReached,
    /// It was sent the stop but did not answer in time.
    NoAnswer,
    /// Its version cannot confirm; it was told to stop.
    OldVersion,
}

impl WhyUnconfirmed {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Offline => "offline",
            Self::NotReached => "not_reached",
            Self::NoAnswer => "no_answer",
            Self::OldVersion => "old_version",
        }
    }
}

pub struct BridgeHubBuilder {
    db: Db,
    identity: DeviceIdentity,
    clock: Arc<dyn Clock>,
    config: HubConfig,
    bus: Option<EventBus>,
    inference: Option<Arc<dyn InferenceBackend>>,
    logs: Option<Arc<dyn LogSource>>,
}

impl BridgeHubBuilder {
    pub fn clock(mut self, clock: Arc<dyn Clock>) -> Self {
        self.clock = clock;
        self
    }

    pub fn config(mut self, config: HubConfig) -> Self {
        self.config = config;
        self
    }

    /// Also publish coarse events on the application's event bus (after
    /// writing them to the durable event log).
    pub fn event_bus(mut self, bus: EventBus) -> Self {
        self.bus = Some(bus);
        self
    }

    /// Serve inference requests *from nodes* (grant `request_inference`).
    pub fn inference_backend(mut self, backend: Arc<dyn InferenceBackend>) -> Self {
        self.inference = Some(backend);
        self
    }

    pub fn log_source(mut self, logs: Arc<dyn LogSource>) -> Self {
        self.logs = Some(logs);
        self
    }

    pub async fn build(self) -> BridgeResult<BridgeHub> {
        let pool = self.db.pool().clone();
        let peers = PeerRepo::new(pool.clone());
        // Whatever the previous run recorded, nobody is connected yet.
        peers.set_all_offline(PeerRole::Node).await?;
        let audit = AuditLog::new(pool.clone(), self.clock.clone());
        let (events, _) = broadcast::channel(1024);
        let inner = Arc::new(HubInner {
            identity: self.identity,
            clock: self.clock.clone(),
            leases: LeaseRepo::new(pool),
            pairing: PairingManager::new(self.clock.clone(), self.config.pairing.clone()),
            services: Services {
                audit,
                peers,
                inference: self.inference,
                logs: self.logs,
                inference_capability: Capability::RequestInference,
                request_timeout: self.config.request_timeout,
            },
            config: self.config,
            sessions: Mutex::new(HashMap::new()),
            strangers: Mutex::default(),
            open: AtomicBool::new(true),
            halted: AtomicBool::new(false),
            halt_reason: Mutex::new(None),
            dispatch_gate: tokio::sync::RwLock::new(()),
            late: Mutex::default(),
            sweep: tokio::sync::Mutex::new(()),
            events,
            bus: self.bus,
            event_log: self.db.events(),
        });
        inner.drop_unconfirmed().await?;
        Ok(BridgeHub { inner })
    }
}

struct HubInner {
    identity: DeviceIdentity,
    clock: Arc<dyn Clock>,
    config: HubConfig,
    leases: LeaseRepo,
    pairing: PairingManager,
    services: Services,
    sessions: Mutex<HashMap<DeviceId, Arc<Link>>>,
    strangers: Mutex<Strangers>,
    /// Whether devices may connect; see [`BridgeHub::close`].
    open: AtomicBool,
    /// The owner's emergency stop. While set nothing is dispatched or offered
    /// to devices, no remote model is called, and nodes are not served inference.
    halted: AtomicBool,
    halt_reason: Mutex<Option<String>>,
    /// Orders new remote work against the emergency stop. Offers and inference
    /// calls hold it shared from their halt check until their message is
    /// queued; [`BridgeHub::halt`] takes it exclusively after setting `halted`
    /// and before its sweep. So work that passed the check before the stop is
    /// visible to the sweep, which takes it back, and its message is queued
    /// before the revocation. Later work sees the flag and is refused.
    /// Revoking a device or its `run_tasks` grant uses the same barrier
    /// before taking its leases back.
    ///
    /// Never wait for a peer while holding it (reserve a [`Link`] slot first),
    /// or one stuck device would delay the stop. Never take it twice in one
    /// call chain: a waiting stop in between would deadlock.
    dispatch_gate: tokio::sync::RwLock<()>,
    /// Devices that were sent work after the flag was set (it was past its
    /// check): the stop tells them again.
    late: Mutex<HashSet<DeviceId>>,
    /// Held by the stop. A device gives its leases back as soon as it is
    /// told; meanwhile that is left to the sweep, which ends and counts them.
    sweep: tokio::sync::Mutex<()>,
    events: broadcast::Sender<HubEvent>,
    bus: Option<EventBus>,
    event_log: EventLog,
}

/// Counts rejected connections from devices nobody paired.
#[derive(Default)]
struct Strangers {
    since: Option<DateTime<Utc>>,
    recorded: u32,
    skipped: u64,
}

impl Strangers {
    /// Whether to write a row now, and how many went unwritten before it.
    fn record(&mut self, now: DateTime<Utc>) -> Option<u64> {
        if self
            .since
            .is_none_or(|t| (now - t).abs() >= chrono::Duration::minutes(1))
        {
            self.since = Some(now);
            self.recorded = 0;
        }
        if self.recorded >= STRANGER_ROWS_PER_MINUTE {
            self.skipped += 1;
            return None;
        }
        self.recorded += 1;
        Some(std::mem::take(&mut self.skipped))
    }
}

/// Cheap to clone; all clones are the same hub.
#[derive(Clone)]
pub struct BridgeHub {
    inner: Arc<HubInner>,
}

impl BridgeHub {
    pub fn builder(db: Db, identity: DeviceIdentity) -> BridgeHubBuilder {
        BridgeHubBuilder {
            db,
            identity,
            clock: Arc::new(SystemClock),
            config: HubConfig::default(),
            bus: None,
            inference: None,
            logs: None,
        }
    }

    pub fn identity(&self) -> &DeviceIdentity {
        &self.inner.identity
    }

    pub fn subscribe(&self) -> broadcast::Receiver<HubEvent> {
        self.inner.events.subscribe()
    }

    pub fn audit(&self) -> &AuditLog {
        &self.inner.services.audit
    }

    // ----- pairing and devices -----

    /// Mint a one-time pairing ticket. `grants` is what this hub will allow
    /// the device that pairs with it; change it later with [`Self::set_grants`].
    pub async fn create_pairing_ticket(&self, grants: GrantSet) -> BridgeResult<PairingTicket> {
        let granted = grants.granted();
        let ticket = self
            .inner
            .pairing
            .create(self.inner.identity.public_key, grants)?;
        self.audit()
            .record(
                None,
                "pairing_code_created",
                AuditOutcome::Info,
                json!({ "code_id": ticket.code_id, "grants": granted }),
            )
            .await?;
        Ok(ticket)
    }

    /// Withdraw an unused pairing ticket.
    pub async fn cancel_pairing_ticket(&self, code_id: &str) -> BridgeResult<bool> {
        let cancelled = self.inner.pairing.cancel(code_id);
        if cancelled {
            self.audit()
                .record(
                    None,
                    "pairing_code_cancelled",
                    AuditOutcome::Info,
                    json!({ "code_id": code_id }),
                )
                .await?;
        }
        Ok(cancelled)
    }

    pub async fn devices(&self) -> BridgeResult<Vec<PeerRecord>> {
        self.inner.services.peers.list(PeerRole::Node).await
    }

    pub async fn device(&self, id: DeviceId) -> BridgeResult<Option<PeerRecord>> {
        Ok(self
            .inner
            .services
            .peers
            .get(id)
            .await?
            .filter(|p| p.role == PeerRole::Node))
    }

    pub fn is_online(&self, id: DeviceId) -> bool {
        self.inner.session(id).is_some()
    }

    pub fn online_devices(&self) -> Vec<DeviceId> {
        let mut ids: Vec<DeviceId> = self.inner.sessions.lock().keys().copied().collect();
        ids.sort();
        ids
    }

    /// The owner compared the check number (see [`crate::pairing::check_number`])
    /// on both screens: from now on the device may do what it is granted.
    /// Returns false if it was confirmed before.
    pub async fn confirm_device(&self, device: DeviceId) -> BridgeResult<bool> {
        let record = self.inner.node(device).await?;
        if record.status != PeerStatus::Active {
            return Err(BridgeError::Revoked);
        }
        if !self
            .inner
            .services
            .peers
            .confirm(device, self.inner.clock.now())
            .await?
        {
            return Ok(false);
        }
        self.audit()
            .record(
                Some(device),
                "pairing_confirmed",
                AuditOutcome::Allowed,
                json!({ "name": record.name, "grants": record.grants.granted() }),
            )
            .await?;
        self.inner.emit(HubEvent::DeviceConfirmed { device });
        if record.grants.serve_inference {
            self.inner.ask_for_models(device).await;
        }
        self.inner.dispatch_pending().await?;
        Ok(true)
    }

    /// Replace what the hub allows a node. Takes effect on the next request;
    /// what is running under a removed grant is stopped.
    pub async fn set_grants(&self, device: DeviceId, grants: GrantSet) -> BridgeResult<()> {
        let before = self.inner.node(device).await?;
        self.inner
            .services
            .peers
            .set_grants(device, &grants)
            .await?;
        self.audit()
            .record(
                Some(device),
                "grants_changed",
                AuditOutcome::Info,
                json!({ "before": before.grants.granted(), "after": grants.granted() }),
            )
            .await?;
        self.inner.emit(HubEvent::GrantsChanged { device });
        if !grants.serve_inference {
            // Calls already past their check start before the stop below.
            self.inner.wait_for_offers_in_flight().await;
        }
        if let Some(link) = self.inner.session(device) {
            if !grants.serve_inference {
                link.stop_calls("stopped: this device's models were switched off");
            }
            if !grants.request_inference {
                link.stop_serving();
            }
        }
        if grants.serve_inference && !before.grants.serve_inference && before.is_trusted() {
            self.inner.ask_for_models(device).await;
        }
        if !grants.run_tasks {
            self.inner.wait_for_offers_in_flight().await;
            self.inner
                .take_back_leases(
                    device,
                    "run_tasks grant removed",
                    RevokeReason::NotAuthorised,
                )
                .await?;
            self.inner.dispatch_pending().await?;
        }
        Ok(())
    }

    /// Revoke a device: its session ends now, reconnects are rejected, its
    /// leases are taken back. The record stays (so the key stays blocked)
    /// until [`Self::forget_device`].
    ///
    /// The connection is cut first: neither a slow device nor the database
    /// can delay that.
    pub async fn revoke_device(&self, device: DeviceId) -> BridgeResult<()> {
        self.inner.cut(device);
        self.inner.node(device).await?;
        if !self
            .inner
            .services
            .peers
            .revoke(device, self.inner.clock.now())
            .await?
        {
            return Ok(());
        }
        // It may have connected again before its record changed.
        self.inner.cut(device);
        self.inner.wait_for_offers_in_flight().await;
        self.audit()
            .record(
                Some(device),
                "device_revoked",
                AuditOutcome::Info,
                json!({}),
            )
            .await?;
        self.inner
            .take_back_leases(device, "device revoked", RevokeReason::NotAuthorised)
            .await?;
        self.inner.emit(HubEvent::DeviceRevoked { device });
        self.inner.dispatch_pending().await
    }

    /// Delete a revoked device's record so it could be paired afresh.
    pub async fn forget_device(&self, device: DeviceId) -> BridgeResult<()> {
        let record = self.inner.node(device).await?;
        if record.status != PeerStatus::Revoked {
            return Err(BridgeError::Conflict(
                "revoke the device before forgetting it".into(),
            ));
        }
        self.inner.services.peers.forget(device).await?;
        self.audit()
            .record(
                Some(device),
                "device_forgotten",
                AuditOutcome::Info,
                json!({}),
            )
            .await
    }

    // ----- sessions -----

    /// Run the protocol handshake on an authenticated connection and, if the
    /// device is paired (or pairs now), start its session.
    pub async fn accept(&self, connection: Box<dyn Connection>) -> BridgeResult<DeviceId> {
        self.inner.clone().accept(connection).await
    }

    /// Accept connections until the listener is shut down. Each handshake
    /// runs concurrently; failures are logged and audited, not returned.
    pub async fn serve(&self, listener: Arc<dyn Listener>) -> BridgeResult<()> {
        let admitting = Arc::new(Semaphore::new(MAX_ADMITTING));
        while let Some(connection) = listener.accept().await? {
            let Ok(turn) = admitting.clone().try_acquire_owned() else {
                tracing::warn!("too many devices saying hello at once, dropping a connection");
                continue;
            };
            let hub = self.clone();
            tokio::spawn(async move {
                let _turn = turn;
                let remote = connection.remote_description();
                if let Err(e) = hub.accept(connection).await {
                    tracing::info!(%remote, error = %e, "bridge session not established");
                }
            });
        }
        Ok(())
    }

    /// Periodic work: expire leases, drop silent sessions, place pending
    /// tasks. Idempotent; call it from a timer ([`Self::spawn_maintenance`])
    /// or directly from tests.
    pub async fn tick(&self) -> BridgeResult<()> {
        self.inner.tick().await
    }

    /// Call [`Self::tick`] every `interval` until the returned task is aborted.
    pub fn spawn_maintenance(&self, interval: Duration) -> tokio::task::JoinHandle<()> {
        let hub = self.clone();
        tokio::spawn(async move {
            let mut timer = tokio::time::interval(interval);
            timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                timer.tick().await;
                if let Err(e) = hub.tick().await {
                    tracing::error!(error = %e, "bridge hub maintenance failed");
                }
            }
        })
    }

    // ----- emergency stop -----

    /// The part of the emergency stop that must not wait for anything: from
    /// here on no device can connect, nothing is dispatched or served and no
    /// remote model is called; calls in flight end. Follow it with
    /// [`Self::halt`], which also tells the devices and keeps the record.
    pub fn stop_now(&self) {
        let inner = &self.inner;
        inner.open.store(false, Ordering::SeqCst);
        inner.halted.store(true, Ordering::SeqCst);
        let links: Vec<Arc<Link>> = inner.sessions.lock().values().cloned().collect();
        for link in links {
            link.stop_inference("stopped: emergency stop");
        }
    }

    /// Engage the emergency stop on the Bridge. Until [`Self::resume`]:
    ///
    /// * no task is offered or dispatched to any device, and
    ///   [`Self::assign_task`] fails with [`BridgeError::Halted`];
    /// * no remote model is called ([`Self::infer`] fails with `Halted`) and
    ///   inference requests from nodes are refused;
    /// * a device that connects is told to halt straight away.
    ///
    /// Right now: every live lease is revoked (the device is told to stop and
    /// its result, should one still arrive, is rejected by the fencing token;
    /// the task is pending again), every inference request in flight on every
    /// session is cancelled, and each connected device on protocol version 2
    /// or later is sent [`Message::Halt`], which stops everything it runs for
    /// this hub. Idempotent; calling it again repeats the sweep.
    ///
    /// The flag lives in memory. An application that persists its emergency
    /// stop calls this again after a restart, before devices reconnect.
    ///
    /// Nothing here waits for the database before devices are told, and an
    /// error does not end the stop: the report says what could not be written
    /// and which devices did not confirm.
    pub async fn halt(&self, reason: &str) -> HaltReport {
        let reason: String = reason
            .chars()
            .filter(|c| !c.is_control())
            .take(200)
            .collect();
        let reason = if reason.trim().is_empty() {
            "emergency stop".to_string()
        } else {
            reason
        };
        let inner = &self.inner;
        inner.halted.store(true, Ordering::SeqCst);
        *inner.halt_reason.lock() = Some(reason.clone());
        // Taken before devices are told, so that leases they give back are
        // accounted for by this sweep. A stop already under way is not waited
        // for until they are told.
        let sweeping = inner.sweep.try_lock().ok();
        let mut report = HaltReport::default();

        // 1. Tell every connected device, all at once.
        let links: Vec<Arc<Link>> = inner.sessions.lock().values().cloned().collect();
        let mut answers = HashMap::new();
        for link in &links {
            report.inference_stopped += link.stop_inference("stopped: emergency stop");
            answers.insert(link.peer, inner.send_halt(link, &reason));
        }
        let _sweeping = match sweeping {
            Some(sweeping) => sweeping,
            None => inner.sweep.lock().await,
        };

        // 2. Work that was already past its halt check (see `dispatch_gate`)
        // may have reached a device after that: stop it there once more.
        drop(inner.dispatch_gate.write().await);
        let late = std::mem::take(&mut *inner.late.lock());
        for link in links.iter().filter(|l| late.contains(&l.peer)) {
            report.inference_stopped += link.stop_inference("stopped: emergency stop");
            answers.insert(link.peer, inner.send_halt(link, &reason));
        }

        // 3. Take every lease back.
        let mut names: HashMap<DeviceId, String> = links
            .iter()
            .map(|l| (l.peer, l.peer_name.clone()))
            .collect();
        match self.devices().await {
            Ok(devices) => names.extend(devices.into_iter().map(|d| (d.device_id, d.name))),
            Err(e) => report.not_recorded("the devices could not be read", &e),
        }
        let mut offline = Vec::new();
        let mut revoking = tokio::task::JoinSet::new();
        for device in names.keys().copied() {
            let leases = inner.sweep_device(device, &mut report).await;
            match links.iter().find(|l| l.peer == device) {
                Some(link) => {
                    let (link, limit) = (link.clone(), inner.config.halt_timeout);
                    revoking.spawn(async move { link.revoke(leases, limit).await });
                }
                None if !leases.is_empty() => offline.push(device),
                None => {}
            }
        }
        while revoking.join_next().await.is_some() {}

        // 4. Who confirmed.
        let mut unconfirmed: Vec<(DeviceId, WhyUnconfirmed)> = offline
            .into_iter()
            .map(|d| (d, WhyUnconfirmed::Offline))
            .collect();
        for (device, answer) in answers {
            let why = match answer {
                None => {
                    report.devices_without_halt += 1;
                    WhyUnconfirmed::OldVersion
                }
                Some(answer) => {
                    let answer = answer.await.unwrap_or(HaltAnswer::NotSent);
                    if answer != HaltAnswer::NotSent {
                        report.devices_told += 1;
                    }
                    match answer {
                        HaltAnswer::Confirmed => continue,
                        HaltAnswer::Sent => WhyUnconfirmed::OldVersion,
                        HaltAnswer::NoAnswer => WhyUnconfirmed::NoAnswer,
                        HaltAnswer::NotSent => WhyUnconfirmed::NotReached,
                    }
                }
            };
            unconfirmed.push((device, why));
        }
        report.unconfirmed = unconfirmed
            .into_iter()
            .map(|(device, why)| UnconfirmedDevice {
                device,
                name: names.remove(&device).unwrap_or_default(),
                why,
            })
            .collect();
        report.unconfirmed.sort_by_key(|d| d.device);

        let recorded = self
            .audit()
            .record(
                None,
                "emergency_stop",
                AuditOutcome::Info,
                json!({
                    "reason": reason,
                    "leases_revoked": report.leases_revoked,
                    "devices_told": report.devices_told,
                    "devices_without_halt": report.devices_without_halt,
                    "inference_stopped": report.inference_stopped,
                    "unconfirmed": report.unconfirmed.iter().map(|d| json!({ "device_id": d.device, "why": d.why.as_str() })).collect::<Vec<_>>(),
                    "not_recorded": report.not_recorded,
                }),
            )
            .await;
        if let Err(e) = recorded {
            report.not_recorded("the stop is missing in the audit trail", &e);
        }
        inner.emit(HubEvent::Halted {
            reason,
            report: report.clone(),
        });
        report
    }

    /// Release the emergency stop: dispatch and remote models work again.
    /// Tasks whose leases the stop took back are offered again only if they
    /// were submitted with `auto_assign`.
    pub async fn resume(&self) -> BridgeResult<()> {
        if !self.inner.halted.swap(false, Ordering::SeqCst) {
            return Ok(());
        }
        *self.inner.halt_reason.lock() = None;
        self.audit()
            .record(
                None,
                "emergency_stop_released",
                AuditOutcome::Info,
                json!({}),
            )
            .await?;
        self.inner.emit(HubEvent::Resumed);
        self.inner.dispatch_pending().await
    }

    /// Whether the emergency stop is engaged on this hub.
    pub fn is_halted(&self) -> bool {
        self.inner.is_halted()
    }

    /// Accept devices again after [`Self::close`] or [`Self::stop_now`].
    pub fn open(&self) {
        self.inner.open.store(true, Ordering::SeqCst);
    }

    /// Refuse new connections, also ones already under way, and cut every
    /// session. Never waits. Tasks go on until their lease runs out.
    pub fn close(&self) {
        self.close_as(CloseReason::Shutdown);
    }

    /// [`Self::close`] for good: the devices also stop what they do for this
    /// hub. They hear it with the goodbye, so no message has to go first.
    pub fn switch_off(&self) {
        self.close_as(CloseReason::SwitchedOff);
    }

    fn close_as(&self, reason: CloseReason) {
        self.inner.open.store(false, Ordering::SeqCst);
        let links: Vec<Arc<Link>> = self.inner.sessions.lock().values().cloned().collect();
        for link in links {
            link.cut(reason);
        }
    }

    /// Close every session (nodes will reconnect to the next hub process).
    pub async fn shutdown(&self) {
        let links: Vec<Arc<Link>> = self.inner.sessions.lock().values().cloned().collect();
        for link in links {
            link.close(Some(CloseReason::Shutdown)).await;
        }
    }

    // ----- leased tasks -----

    /// Hand a task to the Bridge. With `auto_assign` the hub offers it to an
    /// eligible node right away and again whenever its lease ends unfinished.
    pub async fn submit_task(&self, spec: TaskSpec) -> BridgeResult<()> {
        self.inner
            .leases
            .submit(&spec, self.inner.clock.now())
            .await?;
        self.inner.dispatch_pending().await
    }

    /// Offer a pending task to a specific node.
    pub async fn assign_task(&self, task: TaskId, device: DeviceId) -> BridgeResult<Lease> {
        self.inner.offer(task, device, false).await
    }

    /// Cancel an unfinished task and tell its node to stop.
    pub async fn cancel_task(&self, task: TaskId) -> BridgeResult<()> {
        let now = self.inner.clock.now();
        let ended = self.inner.leases.cancel_task(task, now).await?;
        self.audit()
            .record(
                ended.as_ref().map(|l| l.device_id),
                "task_cancelled",
                AuditOutcome::Info,
                json!({ "task_id": task }),
            )
            .await?;
        if let Some(lease) = ended {
            self.inner
                .tell(
                    lease.device_id,
                    Message::LeaseRevoke {
                        lease_id: lease.lease_id,
                        reason: RevokeReason::Cancelled,
                    },
                )
                .await;
        }
        self.inner
            .core_event(
                EventKind::TaskStatusChanged,
                "Bridge task cancelled",
                json!({ "task_id": task, "state": "cancelled", "via": "bridge" }),
            )
            .await?;
        self.inner.emit(HubEvent::TaskCancelled { task });
        Ok(())
    }

    /// Take a task away from its current node (the way out of policy `wait`
    /// when a node will not come back). The next lease has a higher token.
    pub async fn reassign_task(&self, task: TaskId) -> BridgeResult<()> {
        let lease = self
            .inner
            .leases
            .live_lease(task)
            .await?
            .ok_or_else(|| BridgeError::Conflict(format!("task {task} has no live lease")))?;
        self.inner
            .end_lease(
                &lease,
                LeaseState::Revoked,
                "reassigned by operator",
                Some(RevokeReason::Reassigned),
            )
            .await?;
        self.inner.dispatch_pending().await
    }

    /// Make a failed or cancelled task pending again.
    pub async fn requeue_task(&self, task: TaskId) -> BridgeResult<bool> {
        let requeued = self
            .inner
            .leases
            .requeue(task, self.inner.clock.now())
            .await?;
        if requeued {
            self.inner.dispatch_pending().await?;
        }
        Ok(requeued)
    }

    pub async fn task(&self, task: TaskId) -> BridgeResult<Option<BridgeTask>> {
        self.inner.leases.task(task).await
    }

    pub async fn lease(&self, lease: LeaseId) -> BridgeResult<Option<Lease>> {
        self.inner.leases.lease(lease).await
    }

    pub async fn live_lease(&self, task: TaskId) -> BridgeResult<Option<Lease>> {
        self.inner.leases.live_lease(task).await
    }

    pub async fn leases_for_task(&self, task: TaskId) -> BridgeResult<Vec<Lease>> {
        self.inner.leases.leases_for_task(task).await
    }

    // ----- inference, resources, files, logs -----

    /// Send an inference request to a node that serves local models. Usage
    /// comes back in the final event so accounting stays on the hub.
    pub async fn infer(
        &self,
        device: DeviceId,
        model: &str,
        payload: Value,
    ) -> BridgeResult<InferenceStream> {
        if self.inner.is_halted() {
            return Err(BridgeError::Halted);
        }
        let link = self
            .inner
            .usable(device, Capability::ServeInference)
            .await?;
        let slot = link.reserve().await?;
        let _gate = self.inner.dispatch_gate.read().await;
        if self.inner.is_halted() {
            return Err(BridgeError::Halted);
        }
        // Its grant or session may have gone while this waited for the gate:
        // `set_grants` and `revoke_device` change them before their barrier.
        self.inner
            .usable(device, Capability::ServeInference)
            .await?;
        let stream = Services::start_inference(&link, slot, model, payload)?;
        self.inner.work_queued(device);
        Ok(stream)
    }

    /// Models advertised by online nodes the hub may use for inference.
    pub async fn models(&self) -> BridgeResult<Vec<(DeviceId, Value)>> {
        let mut out = Vec::new();
        for peer in self.devices().await? {
            if peer.is_trusted() && peer.grants.serve_inference && self.is_online(peer.device_id) {
                out.extend(peer.models.into_iter().map(|m| (peer.device_id, m)));
            }
        }
        Ok(out)
    }

    pub async fn resources(&self, device: DeviceId) -> BridgeResult<Option<ResourceSnapshot>> {
        Ok(self.inner.node(device).await?.resources)
    }

    /// Newest first.
    pub async fn resource_history(
        &self,
        device: DeviceId,
        limit: u32,
    ) -> BridgeResult<Vec<(DateTime<Utc>, ResourceSnapshot)>> {
        self.inner
            .services
            .peers
            .resource_history(device, limit)
            .await
    }

    /// Online, active nodes whose latest report satisfies `requirements`.
    pub async fn eligible_nodes(&self, requirements: &Requirements) -> BridgeResult<Vec<DeviceId>> {
        Ok(self
            .node_eligibility(requirements)
            .await?
            .into_iter()
            .filter_map(|(id, verdict)| verdict.is_ok().then_some(id))
            .collect())
    }

    /// Every active node with the reason it is not eligible, if any.
    pub async fn node_eligibility(
        &self,
        requirements: &Requirements,
    ) -> BridgeResult<Vec<(DeviceId, Result<(), String>)>> {
        let mut out = Vec::new();
        for peer in self.devices().await? {
            if !peer.is_trusted() {
                continue;
            }
            let verdict = if self.is_online(peer.device_id) {
                check_requirements(peer.resources.as_ref(), &peer.models, requirements)
            } else {
                Err("offline".to_string())
            };
            out.push((peer.device_id, verdict));
        }
        Ok(out)
    }

    /// Push a file into the root the node granted this hub.
    pub async fn send_file(
        &self,
        device: DeviceId,
        local: &Path,
        remote_path: &str,
        overwrite: bool,
    ) -> BridgeResult<FileReceipt> {
        let link = self
            .inner
            .session(device)
            .ok_or(BridgeError::Offline(device))?;
        self.inner
            .services
            .send_file(&link, local, remote_path, overwrite)
            .await
    }

    /// Read a node's log tail (the node must grant `view_logs`).
    pub async fn fetch_logs(&self, device: DeviceId, max_lines: u32) -> BridgeResult<Vec<String>> {
        let link = self
            .inner
            .session(device)
            .ok_or(BridgeError::Offline(device))?;
        self.inner.services.fetch_logs(&link, max_lines).await
    }
}

async fn reject(sink: &mut Box<dyn FrameSink>, reason: RejectReason, detail: &str) {
    match (Message::Reject {
        reason,
        detail: detail.to_string(),
    })
    .encode()
    {
        Ok(frame) => {
            if let Err(e) = sink.send(&frame).await {
                tracing::debug!(error = %e, "could not send reject");
            }
        }
        Err(e) => tracing::debug!(error = %e, "could not encode reject"),
    }
    sink.close().await;
}

impl HubInner {
    fn is_halted(&self) -> bool {
        self.halted.load(Ordering::SeqCst)
    }

    fn emit(&self, event: HubEvent) {
        // No subscriber is normal; the database remains the source of truth.
        if self.events.send(event).is_err() {
            tracing::trace!("no hub event subscribers");
        }
    }

    /// Durable log first, then the in-process bus (a wake-up hint only).
    async fn core_event(&self, kind: EventKind, summary: &str, payload: Value) -> BridgeResult<()> {
        let event = Event::new(kind, summary, payload);
        self.event_log.append(&event).await?;
        if let Some(bus) = &self.bus {
            bus.publish(event);
        }
        Ok(())
    }

    fn session(&self, device: DeviceId) -> Option<Arc<Link>> {
        self.sessions
            .lock()
            .get(&device)
            .filter(|l| !l.is_closed())
            .cloned()
    }

    async fn node(&self, device: DeviceId) -> BridgeResult<PeerRecord> {
        match self.services.peers.get(device).await? {
            Some(record) if record.role == PeerRole::Node => Ok(record),
            _ => Err(BridgeError::not_found("bridge device", device)),
        }
    }

    /// The session of a node the hub itself is allowed to use for `capability`.
    async fn usable(&self, device: DeviceId, capability: Capability) -> BridgeResult<Arc<Link>> {
        let record = self.node(device).await?;
        if record.status != PeerStatus::Active {
            return Err(BridgeError::Revoked);
        }
        if record.confirmed_at.is_none() || !record.grants.allows(capability) {
            return Err(BridgeError::NotGranted(capability));
        }
        self.session(device).ok_or(BridgeError::Offline(device))
    }

    /// End a device's session now, if it has one.
    fn cut(&self, device: DeviceId) {
        let link = self.sessions.lock().get(&device).cloned();
        if let Some(link) = link {
            link.cut(CloseReason::Revoked);
        }
    }

    /// Ask a device for its model list: what it sent before it was allowed to
    /// was refused. An older version sends the list when it connects again.
    async fn ask_for_models(&self, device: DeviceId) {
        if let Some(link) = self.session(device)
            && link.version >= MODELS_REQUEST_VERSION
            && let Err(e) = link.send(Message::ModelsRequest).await
        {
            tracing::debug!(%device, error = %e, "could not ask a device for its models");
        }
    }

    /// Remove devices whose pairing nobody confirmed in time.
    async fn drop_unconfirmed(&self) -> BridgeResult<()> {
        let window =
            chrono::Duration::from_std(self.config.confirm_within).unwrap_or(chrono::Duration::MAX);
        let Some(before) = self.clock.now().checked_sub_signed(window) else {
            return Ok(());
        };
        let peers = &self.services.peers;
        for device in peers.unconfirmed_since(PeerRole::Node, before).await? {
            if !peers.forget_unconfirmed(device).await? {
                continue;
            }
            self.cut(device);
            self.services
                .audit
                .record(
                    Some(device),
                    "pairing_not_confirmed",
                    AuditOutcome::Denied,
                    json!({}),
                )
                .await?;
            self.emit(HubEvent::DeviceRevoked { device });
        }
        Ok(())
    }

    /// Best-effort notification; state is already persisted and will be
    /// reconciled if the message does not arrive.
    async fn tell(&self, device: DeviceId, message: Message) {
        if let Some(link) = self.session(device) {
            let name = message.name();
            if let Err(e) = link.send(message).await {
                tracing::debug!(%device, message = name, error = %e, "node not reachable; will reconcile later");
            }
        }
    }

    async fn accept(self: Arc<Self>, connection: Box<dyn Connection>) -> BridgeResult<DeviceId> {
        if !self.open.load(Ordering::SeqCst) {
            return Err(BridgeError::Closed);
        }
        let peer_key = connection.peer_key();
        let binding = connection.channel_binding();
        let remote = connection.remote_description();
        let (mut sink, mut source) = connection.split();

        let frame = match tokio::time::timeout(self.config.handshake_timeout, source.recv()).await {
            Ok(Ok(Some(frame))) => frame,
            Ok(Ok(None)) => return Err(BridgeError::Closed),
            Ok(Err(e)) => return Err(e),
            Err(_) => {
                sink.close().await;
                return Err(BridgeError::Timeout("hello"));
            }
        };
        let hello: Hello = match Message::decode(&frame) {
            Ok(Message::Hello(hello)) => hello,
            Ok(other) => {
                reject(&mut sink, RejectReason::Malformed, "expected hello").await;
                return Err(BridgeError::Protocol(format!(
                    "expected hello, got {}",
                    other.name()
                )));
            }
            Err(e) => {
                reject(&mut sink, RejectReason::Malformed, "undecodable hello").await;
                return Err(e);
            }
        };
        let Some(version) = negotiate(
            (PROTOCOL_MIN, PROTOCOL_MAX),
            (hello.min_version, hello.max_version),
        ) else {
            reject(
                &mut sink,
                RejectReason::VersionMismatch,
                &format!("hub speaks {PROTOCOL_MIN}..={PROTOCOL_MAX}"),
            )
            .await;
            return Err(BridgeError::VersionMismatch {
                ours_min: PROTOCOL_MIN,
                ours_max: PROTOCOL_MAX,
                theirs_min: hello.min_version,
                theirs_max: hello.max_version,
            });
        };
        let device_name: String = hello
            .device_name
            .chars()
            .filter(|c| !c.is_control())
            .take(64)
            .collect();
        let key_detail = json!({ "remote": remote, "key": peer_key.fingerprint(), "claimed_device": hello.device_id });

        let mut pairing_confirm = None;
        let known = self.services.peers.get_by_key(&peer_key).await?;
        // A paired device that comes with a new code was removed on its own
        // side: it pairs afresh, and its old record goes once the code is good.
        let pairs_again = hello.pairing.is_some()
            && known.as_ref().is_some_and(|r| {
                r.role == PeerRole::Node
                    && r.status == PeerStatus::Active
                    && r.device_id == hello.device_id
            });
        let record = match known {
            Some(record) if record.role != PeerRole::Node => {
                self.services
                    .audit
                    .record(
                        Some(record.device_id),
                        "session_rejected",
                        AuditOutcome::Denied,
                        json!({ "reason": "peer is registered as a hub", "remote": remote }),
                    )
                    .await?;
                reject(
                    &mut sink,
                    RejectReason::IdentityMismatch,
                    "this key is not registered as a node",
                )
                .await;
                return Err(BridgeError::Rejected("peer is registered as a hub".into()));
            }
            Some(record) if record.status == PeerStatus::Revoked => {
                self.services
                    .audit
                    .record(
                        Some(record.device_id),
                        "session_rejected",
                        AuditOutcome::Denied,
                        json!({ "reason": "revoked", "remote": remote }),
                    )
                    .await?;
                reject(&mut sink, RejectReason::Revoked, "device revoked").await;
                return Err(BridgeError::Revoked);
            }
            Some(record) if record.device_id != hello.device_id => {
                self.services.audit.record(Some(record.device_id), "session_rejected", AuditOutcome::Denied, json!({ "reason": "device id does not match pinned key", "claimed": hello.device_id, "remote": remote })).await?;
                reject(
                    &mut sink,
                    RejectReason::IdentityMismatch,
                    "device id does not match key",
                )
                .await;
                return Err(BridgeError::Rejected(
                    "device id does not match pinned key".into(),
                ));
            }
            Some(record) if !pairs_again => record,
            _ => {
                let Some(request) = &hello.pairing else {
                    self.stranger(
                        "session_rejected",
                        json!({ "reason": "unknown device", "peer": key_detail }),
                    )
                    .await?;
                    reject(
                        &mut sink,
                        RejectReason::UnknownDevice,
                        "device is not paired",
                    )
                    .await;
                    return Err(BridgeError::UnknownDevice);
                };
                let verdict = self.pairing.verify(
                    &request.code_id,
                    &request.proof,
                    &binding,
                    &peer_key,
                    &self.identity.public_key,
                    hello.device_id,
                    self.identity.device_id,
                );
                let approval = match verdict {
                    Ok(approval) => approval,
                    Err(failure) => {
                        self.pairing_failed(&mut sink, failure, &request.code_id, &key_detail)
                            .await?;
                        return Err(BridgeError::Pairing(failure));
                    }
                };
                if pairs_again {
                    self.cut(hello.device_id);
                    self.wait_for_offers_in_flight().await;
                    self.take_back_leases(
                        hello.device_id,
                        "device paired again",
                        RevokeReason::NotAuthorised,
                    )
                    .await?;
                    self.services.peers.forget(hello.device_id).await?;
                }
                let now = self.clock.now();
                let record = PeerRecord {
                    device_id: hello.device_id,
                    public_key: peer_key,
                    name: device_name.clone(),
                    role: PeerRole::Node,
                    status: PeerStatus::Active,
                    grants: approval.grants,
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
                match self.services.peers.insert(&record).await {
                    Ok(()) => {}
                    Err(BridgeError::Pairing(failure)) => {
                        self.pairing_failed(&mut sink, failure, &request.code_id, &key_detail)
                            .await?;
                        return Err(BridgeError::Pairing(failure));
                    }
                    Err(e) => return Err(e),
                }
                self.services
                    .audit
                    .record(
                        Some(record.device_id),
                        "pairing_succeeded",
                        AuditOutcome::Allowed,
                        json!({ "code_id": request.code_id, "name": record.name, "key": peer_key.fingerprint(), "grants": record.grants.granted(), "remote": remote }),
                    )
                    .await?;
                self.emit(HubEvent::DevicePaired {
                    device: record.device_id,
                    name: record.name.clone(),
                });
                pairing_confirm = Some(approval.confirm);
                record
            }
        };

        let session_id = Uuid::now_v7();
        let ack = Message::HelloAck(HelloAck {
            version,
            device_id: self.identity.device_id,
            device_name: self.identity.name.clone(),
            session_id,
            heartbeat_interval_ms: u64::try_from(self.config.heartbeat_interval.as_millis())
                .unwrap_or(u64::MAX),
            heartbeat_timeout_ms: u64::try_from(self.config.heartbeat_timeout.as_millis())
                .unwrap_or(u64::MAX),
            pairing_confirm,
        });
        sink.send(&ack.encode()?).await?;

        let device = record.device_id;
        let handler: Arc<dyn LinkHandler> = self.clone();
        let link = Link::start(
            LinkParams {
                peer: device,
                peer_name: record.name,
                session_id,
                version,
                clock: self.clock.clone(),
                send_timeout: self.config.request_timeout,
            },
            sink,
            source,
            handler,
        );
        let previous = self.sessions.lock().insert(device, link);
        if let Some(previous) = previous {
            previous.cut(CloseReason::Replaced);
        }
        // The owner may have removed the device or closed the Bridge between
        // the check above and the session being on record.
        let still = self.services.peers.get(device).await;
        let admitted = matches!(&still, Ok(Some(r)) if r.status == PeerStatus::Active && r.public_key == peer_key);
        if !admitted || !self.open.load(Ordering::SeqCst) {
            let link = self.sessions.lock().get(&device).cloned();
            if let Some(link) = link.filter(|l| l.session_id == session_id) {
                link.cut(if admitted {
                    CloseReason::Shutdown
                } else {
                    CloseReason::Revoked
                });
            }
            still?;
            return Err(if admitted {
                BridgeError::Closed
            } else {
                BridgeError::Revoked
            });
        }
        self.services
            .peers
            .set_online(device, true, self.clock.now())
            .await?;
        self.services
            .audit
            .record(
                Some(device),
                "session_started",
                AuditOutcome::Allowed,
                json!({ "remote": remote, "version": version }),
            )
            .await?;
        self.core_event(
            EventKind::AgentStatusChanged,
            "Bridge device online",
            json!({ "scope": "bridge_device", "device_id": device, "online": true }),
        )
        .await?;
        self.emit(HubEvent::DeviceOnline { device });
        // A device that was away when the stop was engaged is stopped on arrival.
        let halt_reason = self.halt_reason.lock().clone();
        if self.is_halted()
            && let Some(link) = self.session(device)
            && link.version >= HALT_VERSION
            && let Err(e) = link
                .send_halt(halt_reason.unwrap_or_else(|| "emergency stop".into()))
                .await
        {
            tracing::debug!(%device, error = %e, "halt not delivered to a device that just connected");
        }
        Ok(device)
    }

    async fn pairing_failed(
        &self,
        sink: &mut Box<dyn FrameSink>,
        failure: PairingFailure,
        code_id: &str,
        peer: &Value,
    ) -> BridgeResult<()> {
        self.stranger(
            "pairing_failed",
            json!({ "reason": failure.to_string(), "code_id": code_id, "peer": peer }),
        )
        .await?;
        // The peer learns nothing about why.
        reject(sink, RejectReason::PairingFailed, "pairing failed").await;
        Ok(())
    }

    /// Audit what a device nobody paired tried. Anyone on the network can
    /// cause these rows, so only so many are written per minute.
    async fn stranger(&self, action: &str, mut detail: Value) -> BridgeResult<()> {
        let Some(skipped) = self.strangers.lock().record(self.clock.now()) else {
            tracing::debug!(action, "not recorded: too many attempts by unknown devices");
            return Ok(());
        };
        if skipped > 0 {
            detail["not_recorded_before"] = json!(skipped);
        }
        self.services
            .audit
            .record(None, action, AuditOutcome::Denied, detail)
            .await
    }

    /// End a live lease without a result, audit it, tell the node, announce it.
    async fn end_lease(
        &self,
        lease: &Lease,
        state: LeaseState,
        reason: &str,
        notify: Option<RevokeReason>,
    ) -> BridgeResult<bool> {
        let Some(ended) = self
            .leases
            .end_live(lease.lease_id, None, state, reason, self.clock.now())
            .await?
        else {
            return Ok(false);
        };
        self.lease_ended(&ended, reason, notify).await?;
        Ok(true)
    }

    async fn lease_ended(
        &self,
        lease: &Lease,
        reason: &str,
        notify: Option<RevokeReason>,
    ) -> BridgeResult<()> {
        let action = match lease.state {
            LeaseState::Expired => "lease_expired",
            LeaseState::Declined => "lease_declined",
            LeaseState::Released => "lease_released",
            _ => "lease_revoked",
        };
        self.services
            .audit
            .record(
                Some(lease.device_id),
                action,
                AuditOutcome::Info,
                json!({ "task_id": lease.task_id, "lease_id": lease.lease_id, "fencing_token": lease.fencing_token, "reason": reason }),
            )
            .await?;
        if let Some(reason) = notify {
            self.tell(
                lease.device_id,
                Message::LeaseRevoke {
                    lease_id: lease.lease_id,
                    reason,
                },
            )
            .await;
        }
        self.core_event(
            EventKind::TaskStatusChanged,
            "Bridge lease ended; task pending again",
            json!({ "task_id": lease.task_id, "state": "pending", "device_id": lease.device_id, "reason": reason, "via": "bridge" }),
        )
        .await?;
        self.emit(HubEvent::LeaseEnded {
            task: lease.task_id,
            lease: lease.lease_id,
            device: lease.device_id,
            state: lease.state,
        });
        Ok(())
    }

    /// Call right after queuing work for `device`, behind the gate. A stop
    /// engaged by now may have told the device already.
    fn work_queued(&self, device: DeviceId) {
        if self.is_halted() {
            self.late.lock().insert(device);
        }
    }

    /// Send the stop without waiting; `None` for a version that lacks it.
    fn send_halt(
        &self,
        link: &Arc<Link>,
        reason: &str,
    ) -> Option<tokio::task::JoinHandle<HaltAnswer>> {
        (link.version >= HALT_VERSION).then(|| {
            let halt = link
                .clone()
                .halt(reason.to_string(), self.config.halt_timeout);
            tokio::spawn(halt)
        })
    }

    /// The stop takes back what `device` holds. Returns those leases, also
    /// the ones whose end could not be written: the device is told anyway.
    async fn sweep_device(&self, device: DeviceId, report: &mut HaltReport) -> Vec<LeaseId> {
        let leases = match self.leases.live_leases_for_device(device).await {
            Ok(leases) => leases,
            Err(e) => {
                report.not_recorded("a device's work could not be read", &e);
                return Vec::new();
            }
        };
        for lease in &leases {
            // With the database locked every write waits for seconds: after a
            // failure the rest is left to the next sweep.
            if !report.not_recorded.is_empty() {
                report.leases_left += 1;
                continue;
            }
            let ended = self
                .leases
                .end_live(
                    lease.lease_id,
                    None,
                    LeaseState::Revoked,
                    "emergency stop",
                    self.clock.now(),
                )
                .await;
            match ended {
                Ok(None) => {}
                Ok(Some(ended)) => {
                    report.leases_revoked += 1;
                    if let Err(e) = self.lease_ended(&ended, "emergency stop", None).await {
                        report.not_recorded("a task taken back is missing in the records", &e);
                    }
                }
                Err(e) => {
                    report.leases_left += 1;
                    report.not_recorded("a task could not be taken back", &e);
                }
            }
        }
        leases.into_iter().map(|l| l.lease_id).collect()
    }

    /// Wait until offers already past their checks (see `dispatch_gate`)
    /// have written their leases. Call after a device lost its session or its
    /// right to work and before taking its leases back: an offer that checked
    /// the old state would otherwise grant a lease the take-back cannot see.
    async fn wait_for_offers_in_flight(&self) {
        drop(self.dispatch_gate.write().await);
    }

    async fn take_back_leases(
        &self,
        device: DeviceId,
        reason: &str,
        notify: RevokeReason,
    ) -> BridgeResult<()> {
        for lease in self.leases.live_leases_for_device(device).await? {
            self.end_lease(&lease, LeaseState::Revoked, reason, Some(notify))
                .await?;
        }
        Ok(())
    }

    /// Grant and send a lease. `automatic`: placed by the hub, which never
    /// asks a node again that declined the task (the owner still may).
    async fn offer(&self, task: TaskId, device: DeviceId, automatic: bool) -> BridgeResult<Lease> {
        // Room for the offer first: nothing may wait for a device behind the gate.
        let link = self.session(device);
        let (_turn, slot) = match &link {
            Some(link) => (link.offers.acquire().await.ok(), link.reserve().await.ok()),
            None => (None, None),
        };
        // Held until the offer is queued; see `dispatch_gate`.
        let _gate = self.dispatch_gate.read().await;
        if self.is_halted() {
            return Err(BridgeError::Halted);
        }
        let current = self.usable(device, Capability::RunTasks).await?;
        let slot = match (slot, &link) {
            (Some(slot), Some(link)) if link.session_id == current.session_id => slot,
            // The session ended or was replaced meanwhile.
            _ => return Err(BridgeError::Offline(device)),
        };
        let now = self.clock.now();
        let (lease, spec) = if automatic {
            self.leases.grant_unless_declined(task, device, now).await?
        } else {
            self.leases.grant(task, device, now).await?
        };
        self.services
            .audit
            .record(
                Some(device),
                "lease_granted",
                AuditOutcome::Allowed,
                json!({ "task_id": task, "lease_id": lease.lease_id, "fencing_token": lease.fencing_token, "expires_at": lease.expires_at }),
            )
            .await?;
        self.core_event(
            EventKind::TaskAssigned,
            "Task leased to a Bridge device",
            json!({ "task_id": task, "device_id": device, "lease_id": lease.lease_id, "fencing_token": lease.fencing_token, "via": "bridge" }),
        )
        .await?;
        self.emit(HubEvent::LeaseGranted {
            task,
            lease: lease.lease_id,
            device,
            fencing_token: lease.fencing_token,
        });
        // If the session ends before this is delivered the lease stays
        // `offered`: it is re-sent on reconnect or expires.
        slot.send(Self::offer_message(&lease, &spec));
        self.work_queued(device);
        Ok(lease)
    }

    /// Send an offer again to a device that reconnected without having seen
    /// it, unless the lease ended or the emergency stop was engaged meanwhile.
    async fn resend_offer(&self, link: &Link, lease: LeaseId) -> BridgeResult<()> {
        let slot = link.reserve().await?;
        let _gate = self.dispatch_gate.read().await;
        if self.is_halted() {
            return Ok(());
        }
        if let Some(lease) = self.leases.lease(lease).await?
            && lease.state == LeaseState::Offered
            && let Some(task) = self.leases.task(lease.task_id).await?
        {
            slot.send(Self::offer_message(&lease, &task));
            self.work_queued(link.peer);
        }
        Ok(())
    }

    fn offer_message(lease: &Lease, task: &BridgeTask) -> Message {
        Message::LeaseOffer(LeaseOffer {
            lease_id: lease.lease_id,
            task_id: lease.task_id,
            fencing_token: lease.fencing_token,
            // The node is told the bare TTL; the hub's own deadline adds the grace period.
            ttl_ms: lease
                .renew_ms
                .map(|_| u64::try_from(task.lease_ttl.as_millis()).unwrap_or(u64::MAX)),
            requirements: task.requirements.clone(),
            payload: task.payload.clone(),
        })
    }

    /// Offer pending auto-assign tasks to the least loaded eligible node.
    async fn dispatch_pending(&self) -> BridgeResult<()> {
        if self.is_halted() {
            return Ok(());
        }
        let pending = self.leases.pending_auto_tasks(DISPATCH_BATCH).await?;
        if pending.is_empty() {
            return Ok(());
        }
        let online: Vec<DeviceId> = self
            .sessions
            .lock()
            .iter()
            .filter(|(_, l)| !l.is_closed())
            .map(|(d, _)| *d)
            .collect();
        let mut candidates = Vec::new();
        for device in online {
            if let Some(peer) = self.services.peers.get(device).await?
                && peer.is_trusted()
                && peer.role == PeerRole::Node
                && peer.grants.run_tasks
            {
                let load = self.leases.live_leases_for_device(device).await?.len();
                candidates.push((peer, load));
            }
        }
        for task in pending {
            // Nodes that declined are not asked again; nodes that already lost
            // a lease for this task are only used when nobody else is eligible.
            let history = self.leases.leases_for_task(task.task_id).await?;
            let declined: Vec<DeviceId> = history
                .iter()
                .filter(|l| l.state == LeaseState::Declined)
                .map(|l| l.device_id)
                .collect();
            let lost: Vec<DeviceId> = history
                .iter()
                .filter(|l| {
                    matches!(
                        l.state,
                        LeaseState::Expired | LeaseState::Released | LeaseState::Revoked
                    )
                })
                .map(|l| l.device_id)
                .collect();
            let choice = candidates
                .iter_mut()
                .filter(|(peer, _)| !declined.contains(&peer.device_id))
                .filter(|(peer, _)| {
                    check_requirements(peer.resources.as_ref(), &peer.models, &task.requirements)
                        .is_ok()
                })
                .min_by_key(|(peer, load)| (lost.contains(&peer.device_id), *load, peer.device_id));
            let Some((peer, load)) = choice else { continue };
            match self.offer(task.task_id, peer.device_id, true).await {
                Ok(_) => *load += 1,
                // Raced with another assignment or a decline, or the node just
                // dropped: next round.
                Err(BridgeError::Conflict(_) | BridgeError::Offline(_)) => {}
                Err(BridgeError::Halted) => return Ok(()),
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }

    async fn tick(&self) -> BridgeResult<()> {
        self.drop_unconfirmed().await?;
        let now = self.clock.now();
        for lease in self.leases.expire_due(now).await? {
            self.lease_ended(&lease, "not renewed in time", Some(RevokeReason::Expired))
                .await?;
        }
        let timeout = chrono::Duration::from_std(self.config.heartbeat_timeout)
            .unwrap_or(chrono::Duration::MAX);
        let silent: Vec<Arc<Link>> = self
            .sessions
            .lock()
            .values()
            .filter(|l| now.signed_duration_since(l.last_seen()) > timeout)
            .cloned()
            .collect();
        for link in silent {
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
            self.session_ended(&link).await?;
        }
        self.dispatch_pending().await
    }

    /// Mark the device offline unless a newer session already replaced this one.
    async fn session_ended(&self, link: &Arc<Link>) -> BridgeResult<()> {
        {
            let mut sessions = self.sessions.lock();
            if sessions
                .get(&link.peer)
                .is_none_or(|current| current.session_id != link.session_id)
            {
                return Ok(());
            }
            sessions.remove(&link.peer);
        }
        let device = link.peer;
        self.services
            .peers
            .set_online(device, false, self.clock.now())
            .await?;
        let agents = self
            .services
            .peers
            .get(device)
            .await?
            .and_then(|p| p.resources)
            .map(|r| r.running_agents)
            .unwrap_or_default();
        self.services
            .audit
            .record(
                Some(device),
                "session_ended",
                AuditOutcome::Info,
                json!({ "name": link.peer_name }),
            )
            .await?;
        // Unfinished work is kept: leases with policy `wait` stay with the
        // node, the others run out on their own clock and are then reassigned.
        self.core_event(
            EventKind::AgentStatusChanged,
            "Bridge device offline",
            json!({ "scope": "bridge_device", "device_id": device, "online": false, "agents": agents }),
        )
        .await?;
        self.emit(HubEvent::DeviceOffline { device });
        Ok(())
    }

    async fn on_reconcile(&self, link: &Arc<Link>, held: Vec<HeldLeaseInfo>) -> BridgeResult<()> {
        let device = link.peer;
        let now = self.clock.now();
        let (mut confirmed, mut revoked) = (Vec::new(), Vec::new());
        for info in &held {
            // Holding a lease the hub only has as `offered` means the accept got lost.
            let valid = match self.leases.lease(info.lease_id).await? {
                Some(l)
                    if l.device_id == device
                        && l.fencing_token == info.fencing_token
                        && l.task_id == info.task_id =>
                {
                    self.leases.accept(info.lease_id, device, now).await?
                        && self
                            .leases
                            .renew(device, &[info.lease_id], now)
                            .await?
                            .0
                            .len()
                            == 1
                }
                _ => false,
            };
            if valid {
                confirmed.push(info.lease_id);
            } else {
                revoked.push(info.lease_id);
            }
        }
        link.send(Message::ReconcileAck {
            confirmed: confirmed.clone(),
            revoked: revoked.clone(),
        })
        .await?;
        if !revoked.is_empty() {
            self.services
                .audit
                .record(
                    Some(device),
                    "lease_rejected",
                    AuditOutcome::Denied,
                    json!({ "phase": "reconcile", "leases": revoked }),
                )
                .await?;
        }
        // The other direction: leases the hub thinks the node has.
        for lease in self.leases.live_leases_for_device(device).await? {
            if confirmed.contains(&lease.lease_id) {
                continue;
            }
            match lease.state {
                LeaseState::Offered => self.resend_offer(link, lease.lease_id).await?,
                _ => {
                    self.end_lease(
                        &lease,
                        LeaseState::Released,
                        "node no longer holds the lease",
                        None,
                    )
                    .await?;
                }
            }
        }
        self.dispatch_pending().await
    }

    async fn on_result(
        &self,
        link: &Arc<Link>,
        lease_id: LeaseId,
        task: TaskId,
        token: u64,
        outcome: TaskOutcome,
    ) -> BridgeResult<()> {
        let device = link.peer;
        let decision = self
            .leases
            .complete(lease_id, device, token, &outcome, self.clock.now())
            .await?;
        match decision {
            ResultDecision::Accepted => {
                self.services
                    .audit
                    .record(
                        Some(device),
                        "lease_result_accepted",
                        AuditOutcome::Allowed,
                        json!({ "task_id": task, "lease_id": lease_id, "fencing_token": token, "status": outcome.status }),
                    )
                    .await?;
                self.core_event(
                    EventKind::TaskStatusChanged,
                    "Bridge task finished",
                    json!({ "task_id": task, "state": outcome.status, "device_id": device, "via": "bridge" }),
                )
                .await?;
                link.send(Message::ResultAck {
                    lease_id,
                    accepted: true,
                    reason: None,
                })
                .await?;
                self.emit(HubEvent::TaskFinished {
                    task,
                    lease: lease_id,
                    device,
                    outcome,
                });
            }
            ResultDecision::Duplicate => {
                link.send(Message::ResultAck {
                    lease_id,
                    accepted: true,
                    reason: None,
                })
                .await?;
            }
            ResultDecision::Rejected(reason) => {
                self.services
                    .audit
                    .record(
                        Some(device),
                        "lease_rejected",
                        AuditOutcome::Denied,
                        json!({ "phase": "result", "task_id": task, "lease_id": lease_id, "fencing_token": token, "reason": reason }),
                    )
                    .await?;
                link.send(Message::ResultAck {
                    lease_id,
                    accepted: false,
                    reason: Some(reason.clone()),
                })
                .await?;
                self.emit(HubEvent::ResultRejected {
                    task,
                    lease: lease_id,
                    device,
                    reason,
                });
            }
        }
        Ok(())
    }

    async fn refuse_one_way(
        &self,
        link: &Arc<Link>,
        capability: Capability,
        what: &'static str,
    ) -> BridgeResult<()> {
        link.send(Message::Refused {
            what: what.to_string(),
            capability,
        })
        .await?;
        self.emit(HubEvent::RequestRefused {
            device: link.peer,
            capability,
            request: what.to_string(),
        });
        Ok(())
    }
}

impl HubInner {
    async fn handle_message(&self, link: &Arc<Link>, message: Message) -> BridgeResult<()> {
        let device = link.peer;
        // While stopped the hub's models do no work for nodes either.
        if let Message::InferenceRequest { request_id, .. } = &message
            && self.is_halted()
        {
            return link
                .send(Message::InferenceEnd {
                    request_id: *request_id,
                    response: None,
                    usage: None,
                    error: Some("stopped: the emergency stop is engaged on the hub".into()),
                })
                .await;
        }
        let asked = match &message {
            Message::InferenceRequest { request_id, .. } => Some(*request_id),
            _ => None,
        };
        let outcome = self.services.handle_common(link, message).await?;
        // A stop engaged since the check above may have swept this session
        // before the request was registered: then it is cancelled here.
        if let Some(request_id) = asked
            && self.is_halted()
            && link.cancel_serving(request_id)
        {
            tracing::info!(%device, %request_id, "inference for a device cancelled by the emergency stop");
        }
        let message = match outcome {
            CommonOutcome::NotCommon(message) => message,
            CommonOutcome::Handled | CommonOutcome::Goodbye(_) => return Ok(()),
            CommonOutcome::Refused { capability, what } => {
                self.emit(HubEvent::RequestRefused {
                    device,
                    capability,
                    request: what.to_string(),
                });
                return Ok(());
            }
            CommonOutcome::FileReceived { path, size } => {
                self.emit(HubEvent::FileReceived { device, path, size });
                return Ok(());
            }
            CommonOutcome::InferenceCompleted {
                model,
                usage,
                error,
            } => {
                self.core_event(
                    EventKind::ModelRequestCompleted,
                    "Remote model request completed",
                    json!({ "device_id": device, "model": model, "usage": usage, "error": error, "via": "bridge" }),
                )
                .await?;
                self.emit(HubEvent::InferenceCompleted {
                    device,
                    model,
                    usage,
                    error,
                });
                return Ok(());
            }
        };
        let now = self.clock.now();
        match message {
            Message::Heartbeat { seq, leases } => {
                let (renewed, revoked) = self.leases.renew(device, &leases, now).await?;
                link.send(Message::HeartbeatAck {
                    seq,
                    renewed,
                    revoked,
                })
                .await
            }
            Message::Reconcile { held } => self.on_reconcile(link, held).await,
            Message::LeaseAccept { lease_id } => {
                if self.leases.accept(lease_id, device, now).await? {
                    if let Some(lease) = self.leases.lease(lease_id).await? {
                        self.emit(HubEvent::LeaseAccepted {
                            task: lease.task_id,
                            lease: lease_id,
                            device,
                        });
                    }
                    Ok(())
                } else {
                    self.services
                        .audit
                        .record(
                            Some(device),
                            "lease_rejected",
                            AuditOutcome::Denied,
                            json!({ "phase": "accept", "lease_id": lease_id }),
                        )
                        .await?;
                    link.send(Message::LeaseRevoke {
                        lease_id,
                        reason: RevokeReason::Superseded,
                    })
                    .await
                }
            }
            Message::LeaseDecline { lease_id, reason } => {
                let reason: String = reason.chars().take(500).collect();
                if let Some(ended) = self
                    .leases
                    .end_live(lease_id, Some(device), LeaseState::Declined, &reason, now)
                    .await?
                {
                    self.lease_ended(&ended, &reason, None).await?;
                    self.emit(HubEvent::LeaseDeclined {
                        task: ended.task_id,
                        lease: lease_id,
                        device,
                        reason,
                    });
                    self.dispatch_pending().await?;
                }
                Ok(())
            }
            Message::HaltAck => {
                if !link.halt_answered() {
                    tracing::warn!(%device, "ignored an answer to a halt that was not sent");
                }
                Ok(())
            }
            Message::LeaseRelease { lease_id, reason } => {
                // A stop under way takes this lease back itself. Not waited
                // for: the peer's answer to the stop comes on this session.
                if self.is_halted() && self.sweep.try_lock().is_err() {
                    return Ok(());
                }
                let reason: String = reason.chars().take(500).collect();
                if let Some(ended) = self
                    .leases
                    .end_live(lease_id, Some(device), LeaseState::Released, &reason, now)
                    .await?
                {
                    self.lease_ended(&ended, &reason, None).await?;
                    self.dispatch_pending().await?;
                }
                Ok(())
            }
            Message::TaskEvent {
                lease_id,
                fencing_token,
                update,
                ..
            } => {
                let (status, progress) = match &update {
                    TaskUpdate::Status { state } => (Some(state.as_str()), None),
                    TaskUpdate::Progress { fraction, .. } => (None, Some(f64::from(*fraction))),
                    TaskUpdate::Log { .. } => (None, None),
                };
                let current = if status.is_some() || progress.is_some() {
                    self.leases
                        .record_progress(lease_id, device, fencing_token, status, progress, now)
                        .await?
                } else {
                    self.leases
                        .is_current(lease_id, device, fencing_token, now)
                        .await?
                };
                if !current {
                    // A node working under a stale lease is told to stop.
                    return link
                        .send(Message::LeaseRevoke {
                            lease_id,
                            reason: RevokeReason::Superseded,
                        })
                        .await;
                }
                if let Some(lease) = self.leases.lease(lease_id).await? {
                    self.emit(HubEvent::TaskUpdate {
                        task: lease.task_id,
                        lease: lease_id,
                        device,
                        update,
                    });
                }
                Ok(())
            }
            Message::TaskResult {
                lease_id,
                task_id,
                fencing_token,
                outcome,
            } => {
                self.on_result(link, lease_id, task_id, fencing_token, outcome)
                    .await
            }
            Message::ModelsAdvertise { models } => {
                if !self
                    .services
                    .check(link, Capability::ServeInference, "models_advertise")
                    .await?
                {
                    return self
                        .refuse_one_way(link, Capability::ServeInference, "models_advertise")
                        .await;
                }
                if models.len() > MAX_ADVERTISED_MODELS {
                    return Err(BridgeError::Protocol(format!(
                        "{} models advertised",
                        models.len()
                    )));
                }
                self.services.peers.set_models(device, &models).await?;
                self.core_event(
                    EventKind::ModelsDiscovered,
                    "Bridge device advertised models",
                    json!({ "device_id": device, "count": models.len(), "via": "bridge" }),
                )
                .await?;
                self.emit(HubEvent::ModelsChanged { device, models });
                self.dispatch_pending().await
            }
            Message::ResourceReport { snapshot } => {
                if !self
                    .services
                    .check(link, Capability::ReportResources, "resource_report")
                    .await?
                {
                    return self
                        .refuse_one_way(link, Capability::ReportResources, "resource_report")
                        .await;
                }
                self.services
                    .peers
                    .record_resources(device, &snapshot, now, self.config.resource_history)
                    .await?;
                self.emit(HubEvent::ResourcesUpdated { device });
                self.dispatch_pending().await
            }
            other => Err(BridgeError::Protocol(format!(
                "unexpected {} from a node",
                other.name()
            ))),
        }
    }
}

#[async_trait]
impl LinkHandler for HubInner {
    async fn on_message(&self, link: &Arc<Link>, message: Message) -> BridgeResult<()> {
        let name = message.name();
        match self.handle_message(link, message).await {
            // While stopped, a database error must not end a session: the
            // device's answer to the stop comes on it. Its work is taken
            // back by the sweep.
            Err(BridgeError::Storage(error)) if self.is_halted() => {
                tracing::error!(peer = %link.peer, message = name, %error, "bridge message not recorded during the emergency stop");
                Ok(())
            }
            other => other,
        }
    }

    async fn on_closed(&self, link: &Arc<Link>) {
        if let Err(e) = self.session_ended(link).await {
            tracing::error!(device = %link.peer, error = %e, "could not record the end of a bridge session");
        }
    }
}
