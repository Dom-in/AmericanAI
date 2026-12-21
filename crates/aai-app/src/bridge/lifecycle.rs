//! Opening and closing: the listener, the connection to the main computer,
//! and keeping both in step with the settings and the emergency stop.

use super::*;
use crate::AppCore;
use aai_bridge::hub::HubEvent;
use aai_bridge::net;
use aai_bridge::node::NodeConfig;
use aai_bridge::peers::{PeerRecord, PeerRepo, PeerRole, PeerStatus};
use aai_bridge::resources::{StaticInventory, SysinfoProbe};
use aai_bridge::transport::noise::{NoiseConfig, NoiseTcpDialer};
use aai_core::{CoreResult, EventKind};
use aai_workforce::{DeviceModels, GatewayInferenceBackend, follow_emergency_stop};
use std::net::IpAddr;
use std::time::Duration;
use tokio::sync::broadcast::error::RecvError;

const MAINTENANCE: Duration = Duration::from_secs(5);
/// On the home network a PC that came back is found again soon.
const TRY_AGAIN_WITHIN: Duration = Duration::from_secs(10);
/// How often a missing address or a port in use is looked at again.
const LOOK_AGAIN: Duration = Duration::from_secs(15);

impl AppCore {
    pub(super) async fn bridge_settings(&self) -> CoreResult<BridgeSettings> {
        Ok(self.db.settings().get(SETTING).await?.unwrap_or_default())
    }

    pub(super) async fn save_bridge_settings(&self, s: &BridgeSettings) -> CoreResult<()> {
        Ok(self.db.settings().set(SETTING, s).await?)
    }

    pub(super) fn bridge_peers(&self) -> PeerRepo {
        PeerRepo::new(self.db.pool().clone())
    }

    /// The main computer this one is linked to, if any.
    pub(super) async fn bridge_main(&self) -> CoreResult<Option<PeerRecord>> {
        let mains = self.bridge_peers().list(PeerRole::Hub).await?;
        Ok(mains.into_iter().find(|m| m.status == PeerStatus::Active))
    }

    /// Bring the Bridge up, if the owner left it on: at start, and after an
    /// emergency stop. Failing to is shown on the page and never keeps the
    /// app from starting.
    pub async fn start_bridge(&self) {
        let _change = self.bridge.change.lock().await;
        if let Err(e) = self.close_left_requests().await {
            tracing::error!(error = %e, "tasks left from a linked computer could not be closed");
        }
        if let Err(e) = self.bridge_apply().await {
            tracing::error!(error = %e, "the Bridge could not be started");
        }
    }

    /// The emergency stop: nothing here waits or fails.
    pub(crate) fn bridge_stop_now(&self) {
        self.bridge.shut(true);
    }

    /// Make what runs match the settings. The caller holds `change`.
    pub(super) async fn bridge_apply(&self) -> CoreResult<()> {
        let settings = self.bridge_settings().await?;
        if self.is_stopped() {
            return Ok(());
        }
        if !settings.on {
            self.bridge.shut(false);
            return Ok(());
        }
        let engine = self.bridge_engine().await?;
        // Ends the halt of an emergency stop that was released.
        engine.hub.resume().await?;
        self.bridge_listen(&engine, &settings).await;
        match self.bridge_main().await? {
            Some(main) => self.bridge_dial(&engine, &main),
            None => self.bridge.parts().dialing = None,
        }
        // Engaged meanwhile: it may have come before what was opened above.
        if self.is_stopped() {
            self.bridge.shut(true);
        }
        Ok(())
    }

    /// Hub and node over this installation's identity. The caller holds
    /// `change`.
    pub(super) async fn bridge_engine(&self) -> CoreResult<Arc<Engine>> {
        if let Some(engine) = self.bridge.engine_if_built() {
            return Ok(engine);
        }
        let keys = Keys(self.secrets.clone());
        let identity = match DeviceIdentity::load_or_create(&self.db, &keys, &computer_name()).await
        {
            Ok(identity) => identity,
            Err(e) => {
                if matches!(e, BridgeError::KeyStore(_)) {
                    self.bridge.parts().problem = Some(BridgeProblem::KeyMissing);
                }
                return Err(e.into());
            }
        };
        let hub = BridgeHub::builder(self.db.clone(), identity.clone())
            .build()
            .await?;
        let own_models = GatewayInferenceBackend::new(self.gateway.clone()).on_this_pc_only();
        let probe = SysinfoProbe::new(Arc::new(StaticInventory::default()));
        let node = BridgeNode::builder(self.db.clone(), identity.clone())
            .inference_backend(Arc::new(own_models))
            .resource_probe(Arc::new(probe))
            .executor(Arc::new(super::work::WorkForMain { core: self.clone() }))
            .config(NodeConfig {
                backoff_max: TRY_AGAIN_WITHIN,
                ..NodeConfig::default()
            })
            .build()
            .await?;
        // Closed until the settings say otherwise.
        hub.close();
        node.stop_now();
        self.gateway.set_paired_devices(Arc::new(
            DeviceModels::new(hub.clone()).with_emergency_stop(self.emergency_stop.clone()),
        ));
        let work = RemoteWork::new(
            hub.clone(),
            self.tasks.clone(),
            self.engine.store().clone(),
            Arc::new(self.staff.clone()),
            &self.db,
            self.emergency_stop.clone(),
        );
        let followers = vec![
            work.clone().spawn().abort_handle(),
            self.follow_bridge_hub(&hub),
            self.look_after_bridge(),
            follow_emergency_stop(hub.clone(), &self.bus, self.emergency_stop.clone())
                .abort_handle(),
            hub.spawn_maintenance(MAINTENANCE).abort_handle(),
        ];
        let engine = Arc::new(Engine {
            identity,
            hub,
            node,
            work,
            followers,
        });
        {
            let mut parts = self.bridge.parts();
            parts.engine = Some(engine.clone());
            if parts.problem == Some(BridgeProblem::KeyMissing) {
                parts.problem = None;
            }
        }
        for device in engine.hub.devices().await? {
            self.sync_device_account(device.device_id, false).await;
        }
        Ok(engine)
    }

    /// Listen where the owner chose, or say why that is not possible now.
    async fn bridge_listen(&self, engine: &Engine, settings: &BridgeSettings) {
        let wanted = settings.address.zip(settings.port);
        let Some(address) = wanted.map(SocketAddr::from) else {
            let mut parts = self.bridge.parts();
            parts.listening = None;
            parts.problem = None;
            return;
        };
        {
            let mut parts = self.bridge.parts();
            if parts
                .listening
                .as_ref()
                .is_some_and(|l| l.address == address)
            {
                engine.hub.open();
                return;
            }
            parts.listening = None;
        }
        let bound = if has_address(address.ip()) {
            let key = engine.identity.private_key().clone();
            NoiseTcpListener::bind(&address.to_string(), key, NoiseConfig::default())
                .await
                .map_err(|e| {
                    tracing::warn!(%address, error = %e, "the Bridge cannot listen");
                    BridgeProblem::PortInUse
                })
        } else {
            Err(BridgeProblem::AddressGone)
        };
        let mut parts = self.bridge.parts();
        match bound {
            Ok(listener) => {
                let listener = Arc::new(listener);
                engine.hub.open();
                let (hub, accepting) = (engine.hub.clone(), listener.clone());
                let serving = tokio::spawn(async move {
                    if let Err(e) = hub.serve(accepting).await {
                        tracing::error!(error = %e, "the Bridge stopped accepting computers");
                    }
                });
                parts.listening = Some(Listening {
                    address,
                    listener,
                    serving: serving.abort_handle(),
                });
                parts.problem = None;
            }
            Err(problem) => {
                engine.hub.close();
                parts.problem = Some(problem);
            }
        }
    }

    /// Keep connected to the main computer.
    pub(super) fn bridge_dial(&self, engine: &Engine, main: &PeerRecord) {
        let mut parts = self.bridge.parts();
        let running = |d: &Dialing| d.main == main.device_id && !d.task.is_finished();
        if parts.dialing.as_ref().is_some_and(running) {
            return;
        }
        parts.dialing = None;
        parts.main_problem = None;
        engine.node.allow_again();
        let address = main.address.clone();
        let Some(addr) = address.filter(|a| net::parse_address(a).is_ok()) else {
            parts.main_problem = Some(MainProblem::NoAddress);
            return;
        };
        let dialer = Arc::new(NoiseTcpDialer {
            addr,
            private: engine.identity.private_key().clone(),
            hub_key: main.public_key,
            config: NoiseConfig::default(),
        });
        let (stop, signal) = CancelHandle::new();
        let (node, core, main_id) = (engine.node.clone(), self.clone(), main.device_id);
        let task = tokio::spawn(async move {
            let Err(e) = node.run(dialer, signal).await else {
                return;
            };
            tracing::warn!(error = %e, "no longer connecting to the main computer");
            if matches!(e, BridgeError::Revoked | BridgeError::UnknownDevice)
                && let Err(e) = core
                    .end_requests(None, "the computers are no longer linked")
                    .await
            {
                tracing::error!(error = %e, "work for a computer that is no longer linked was not stopped");
            }
            let mut parts = core.bridge.parts();
            if parts.dialing.as_ref().is_some_and(|d| d.main == main_id) {
                parts.main_problem = Some(match e {
                    BridgeError::Revoked | BridgeError::UnknownDevice => MainProblem::RemovedThere,
                    BridgeError::PeerKeyMismatch => MainProblem::AnotherComputer,
                    BridgeError::VersionMismatch { .. } => MainProblem::Version,
                    _ => MainProblem::Refused,
                });
            }
        });
        parts.dialing = Some(Dialing {
            main: main.device_id,
            stop,
            task: task.abort_handle(),
        });
    }

    /// Computers that come, go or offer other models, as gateway accounts.
    fn follow_bridge_hub(&self, hub: &BridgeHub) -> AbortHandle {
        let (core, hub) = (self.clone(), hub.clone());
        let mut events = hub.subscribe();
        tokio::spawn(async move {
            loop {
                match events.recv().await {
                    // The page reads the rest from the hub; here only what
                    // the other parts of the app have to know.
                    Ok(HubEvent::DevicePaired { .. }) => core.bridge.parts().code = None,
                    Ok(HubEvent::DeviceOnline { device }) => {
                        core.device_account_is_back(device).await;
                    }
                    Ok(
                        HubEvent::ModelsChanged { device, .. }
                        | HubEvent::DeviceConfirmed { device }
                        | HubEvent::GrantsChanged { device }
                        | HubEvent::DeviceRevoked { device },
                    ) => core.sync_device_account(device, false).await,
                    // The other computers were told; now they are cut off.
                    Ok(HubEvent::Halted { .. }) if core.is_stopped() => hub.close(),
                    Ok(_) => {}
                    Err(RecvError::Lagged(missed)) => {
                        tracing::warn!(missed, "Bridge events missed; reading everything again");
                        if core.is_stopped() {
                            hub.close();
                        }
                        match hub.devices().await {
                            Ok(all) => {
                                for d in all {
                                    core.sync_device_account(d.device_id, false).await;
                                }
                            }
                            Err(e) => {
                                tracing::error!(error = %e, "paired computers could not be read");
                            }
                        }
                    }
                    Err(RecvError::Closed) => break,
                }
            }
        })
        .abort_handle()
    }

    /// When the emergency stop is released, open again what was open.
    pub(crate) fn follow_bridge_resume(&self) {
        let core = self.clone();
        let mut events = self.bus.subscribe();
        tokio::spawn(async move {
            loop {
                match events.recv().await {
                    Ok(e) if e.kind == EventKind::EmergencyResume => core.start_bridge().await,
                    Ok(_) => {}
                    Err(RecvError::Lagged(_)) => {
                        if !core.is_stopped() {
                            core.start_bridge().await;
                        }
                    }
                    Err(RecvError::Closed) => break,
                }
            }
        });
    }

    /// The chosen address can go (another network, a new lease) and come
    /// back, and a port can become free.
    fn look_after_bridge(&self) -> AbortHandle {
        let core = self.clone();
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(LOOK_AGAIN).await;
                if let Err(e) = core.take_back_left(false).await {
                    tracing::error!(error = %e, "a task on a linked computer could not be taken back");
                }
                let gone = {
                    let mut parts = core.bridge.parts();
                    let gone = parts
                        .listening
                        .as_ref()
                        .is_some_and(|l| !has_address(l.address.ip()));
                    if gone {
                        parts.listening = None;
                        parts.problem = Some(BridgeProblem::AddressGone);
                    }
                    matches!(
                        parts.problem,
                        Some(BridgeProblem::AddressGone | BridgeProblem::PortInUse)
                    )
                };
                if gone {
                    core.start_bridge().await;
                }
            }
        })
        .abort_handle()
    }
}

/// Whether this computer has `ip` right now.
fn has_address(ip: IpAddr) -> bool {
    let own = net::local_addresses();
    ip.is_loopback() || own.iter().any(|a| IpAddr::V4(a.ip) == ip)
}

/// A free port for `ip`: the usual one, or one of the next.
pub(super) async fn free_port(ip: Ipv4Addr) -> Option<u16> {
    for port in DEFAULT_PORT..DEFAULT_PORT + PORTS_TRIED {
        if tokio::net::TcpListener::bind((ip, port)).await.is_ok() {
            return Some(port);
        }
    }
    None
}
