//! What the Bridge Network page shows. No key and no code is in here.

use super::*;
use crate::AppCore;
use aai_bridge::app::InferenceBackend;
use aai_bridge::net::{LocalAddress, local_addresses};
use aai_bridge::pairing::check_number;
use aai_bridge::peers::{PeerRecord, PeerRole, PeerStatus};
use aai_core::{CoreError, CoreResult};
use aai_security::Actor;
use aai_workforce::GatewayInferenceBackend;
use chrono::{DateTime, Utc};

/// Why this computer cannot be reached although the owner turned it on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum BridgeProblem {
    /// It no longer has the address the owner chose.
    AddressGone,
    /// Another program listens on the port.
    PortInUse,
    /// The key is not in the credential store (e.g. the data came from
    /// another computer). Only starting over helps.
    KeyMissing,
}

/// Why this computer does not try to reach the main one any more.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MainProblem {
    /// This computer was removed there, or the pairing not confirmed.
    RemovedThere,
    /// Something else answers at its address.
    AnotherComputer,
    /// One of the two needs an update.
    Version,
    NoAddress,
    Refused,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PairedComputer {
    pub id: DeviceId,
    pub name: String,
    pub connected: bool,
    /// The owner has not confirmed the pairing here yet.
    pub waiting: bool,
    /// While `waiting`: the other screen has to show the same number.
    pub check_number: Option<String>,
    pub paired_at: DateTime<Utc>,
    pub last_seen_at: Option<DateTime<Utc>>,
    /// Main computer: it may use our models. Others: we use theirs.
    pub models_allowed: bool,
    pub reports_allowed: bool,
    /// Main computer: it may send tasks here. Others: they may be given ours.
    pub tasks_allowed: bool,
    /// Models it offers us, as last heard.
    pub models: Vec<String>,
    pub cpu_percent: Option<f32>,
    pub memory_total_bytes: Option<u64>,
    pub memory_available_bytes: Option<u64>,
    /// `ip:port`; only for the main computer.
    pub address: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct BridgeStatus {
    pub on: bool,
    /// The emergency stop is on: nothing is connected, whatever `on` says.
    pub stopped: bool,
    pub this_computer: String,
    /// The owner chose that others may connect to this computer.
    pub accepts_computers: bool,
    /// Where they reach it; `None` when they cannot right now.
    pub listening: Option<SocketAddr>,
    pub problem: Option<BridgeProblem>,
    pub addresses: Vec<LocalAddress>,
    /// A code is out and unused until then.
    pub code_expires_at: Option<DateTime<Utc>>,
    /// The computers whose models this one can use.
    pub computers: Vec<PairedComputer>,
    /// The computer that can use the models of this one.
    pub main: Option<PairedComputer>,
    pub main_problem: Option<MainProblem>,
    /// What this computer offers when the owner shares it.
    pub own_models: Vec<String>,
    /// How tasks of the main computer are done here, once set up for it.
    pub work: Option<WorkSetup>,
    /// Its tasks: open ones first, then the last ones that ended.
    pub requests: Vec<WorkRequest>,
    /// False: this person may not see the company that does them, so their
    /// title and text, how they ended and the folder are left out.
    pub may_see_work: bool,
}

fn model_names(models: &[serde_json::Value]) -> Vec<String> {
    let ids = models
        .iter()
        .filter_map(|m| aai_bridge::resources::model_id(m));
    let mut names: Vec<String> = ids.map(str::to_string).collect();
    names.sort();
    names.dedup();
    names
}

impl AppCore {
    /// The page as `actor` may see it.
    pub async fn bridge_status(&self, actor: &Actor) -> CoreResult<BridgeStatus> {
        let settings = self.bridge_settings().await?;
        let engine = self.bridge.engine_if_built();
        let mut computers = Vec::new();
        for p in self.bridge_peers().list(PeerRole::Node).await? {
            if p.status == PeerStatus::Active {
                let connected = engine
                    .as_ref()
                    .is_some_and(|e| e.hub.is_online(p.device_id));
                computers.push(self.paired_computer(p, connected).await?);
            }
        }
        let main = match self.bridge_main().await? {
            Some(p) => {
                let connected = engine.as_ref().is_some_and(|e| e.node.is_connected());
                Some(self.paired_computer(p, connected).await?)
            }
            None => None,
        };
        let own = GatewayInferenceBackend::new(self.gateway.clone()).on_this_pc_only();
        let own_models = model_names(&own.models().await);
        let mut work = self.work_setup_for(main.as_ref().map(|m| m.id)).await?;
        let store = super::work::Requests::new(&self.db);
        let mut requests = store.open().await?;
        requests.extend(store.recent().await?);
        let may_see_work = self.may_see_work(actor).await?;
        if !may_see_work {
            if let Some(w) = &mut work {
                w.folder.clear();
            }
            for r in &mut requests {
                r.title.clear();
                r.body.clear();
                r.detail = None;
                r.task_id = None;
            }
        }
        let parts = self.bridge.parts();
        let now = Utc::now();
        Ok(BridgeStatus {
            on: settings.on,
            stopped: self.is_stopped(),
            this_computer: engine
                .as_ref()
                .map_or_else(computer_name, |e| e.identity.name.clone()),
            accepts_computers: settings.address.is_some(),
            listening: parts.listening.as_ref().map(|l| l.address),
            problem: parts.problem.filter(|_| settings.on),
            addresses: local_addresses(),
            code_expires_at: parts.code.as_ref().map(|c| c.1).filter(|t| *t > now),
            main_problem: parts.main_problem.filter(|_| settings.on && main.is_some()),
            computers,
            main,
            own_models,
            work,
            requests,
            may_see_work,
        })
    }

    async fn paired_computer(&self, p: PeerRecord, connected: bool) -> CoreResult<PairedComputer> {
        let waiting = p.confirmed_at.is_none();
        let check_number = if waiting {
            self.check_number_of(&p).await?
        } else {
            None
        };
        let report = p.resources.filter(|_| p.grants.report_resources);
        Ok(PairedComputer {
            id: p.device_id,
            name: p.name,
            connected,
            waiting,
            check_number,
            paired_at: p.paired_at,
            last_seen_at: p.last_seen_at,
            models_allowed: p.grants.serve_inference,
            reports_allowed: p.grants.report_resources,
            tasks_allowed: p.grants.run_tasks,
            models: model_names(&p.models),
            cpu_percent: report.as_ref().and_then(|r| r.cpu.usage_percent),
            memory_total_bytes: report.as_ref().map(|r| r.memory.total_bytes),
            memory_available_bytes: report.as_ref().map(|r| r.memory.available_bytes),
            address: p.address,
        })
    }

    async fn check_number_of(&self, p: &PeerRecord) -> CoreResult<Option<String>> {
        let own = {
            let parts = self.bridge.parts();
            if let Some(known) = parts.numbers.get(&p.device_id) {
                return Ok(Some(known.clone()));
            }
            match &parts.engine {
                Some(engine) => engine.identity.public_key,
                // Not opened since the start: nothing to compare yet.
                None => return Ok(None),
            }
        };
        let (hub, node) = match p.role {
            PeerRole::Node => (own, p.public_key),
            PeerRole::Hub => (p.public_key, own),
        };
        let number = tokio::task::spawn_blocking(move || check_number(&hub, &node))
            .await
            .map_err(|e| CoreError::Internal(format!("check number: {e}")))?;
        self.bridge
            .parts()
            .numbers
            .insert(p.device_id, number.clone());
        Ok(Some(number))
    }
}
