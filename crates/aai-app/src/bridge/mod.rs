//! The Bridge Network page: linking computers of the owner's, so that this
//! one can use the AI models running on another.
//!
//! One computer is the **main** one: it listens on an address the owner chose
//! and makes the pairing codes (`aai_bridge::hub`). The others dial it and,
//! when their owner allows it, answer model requests with the models running
//! on them (`aai_bridge::node`), and do single tasks for the main one in a
//! folder they chose ([`work`]). No files travel, and a computer never passes
//! on the models of a third one.
//!
//! What holds here, whatever the page does:
//!
//! * Off until the owner turns it on; no port is open before that, and never
//!   one on all addresses or on a public one (`aai_bridge::net`).
//! * The private key lives in the credential store, codes only in memory.
//! * A new pairing is allowed nothing until the owner confirmed on *this*
//!   side that both screens show the same number. Then it may report how busy
//!   it is. Using or sharing models is a separate switch on each side, and
//!   both have to be on.
//! * Removing a computer cuts its connection before anything else happens.
//! * The emergency stop closes the port and every connection
//!   ([`AppCore::bridge_stop_now`]); they come back when it is released.
//!
//! Every change is authorised for the signed-in person and audited; the
//! Bridge keeps its own trail of connections and refusals (`bridge_audit`).
//!
//! [`AppCore::bridge_stop_now`]: crate::AppCore

mod actions;
mod devices;
mod lifecycle;
mod view;
mod work;

pub use actions::{BridgePermission, JoinFailure, JoinOutcome, PairingCode};
pub use view::{BridgeProblem, BridgeStatus, MainProblem, PairedComputer};
pub(crate) use work::company_folders;
pub use work::{
    HandOver, HandOverStage, RequestId, RequestState, WorkModel, WorkRequest, WorkRules, WorkSetup,
};

use aai_bridge::app::CancelHandle;
use aai_bridge::hub::BridgeHub;
use aai_bridge::identity::{DeviceIdentity, KeyStore};
use aai_bridge::node::BridgeNode;
use aai_bridge::protocol::LeaseId;
use aai_bridge::transport::noise::NoiseTcpListener;
use aai_bridge::{BridgeError, BridgeResult};
use aai_core::id::DeviceId;
use aai_gateway::SecretStore;
use aai_workforce::RemoteWork;
use data_encoding::HEXLOWER;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use tokio::task::AbortHandle;

const SETTING: &str = "bridge_network";
/// Tried first; the next free one is taken when it is in use.
const DEFAULT_PORT: u16 = 47_873;
const PORTS_TRIED: u16 = 20;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
struct BridgeSettings {
    on: bool,
    /// Where this computer listens as the main one; `None`: it does not.
    address: Option<Ipv4Addr>,
    port: Option<u16>,
}

#[derive(Default)]
pub(crate) struct Bridge {
    /// Held while the Bridge is opened, closed or paired. The emergency stop
    /// and switching off do not wait for it.
    change: tokio::sync::Mutex<()>,
    parts: Mutex<Parts>,
    /// Held while a task for the main computer is done: one at a time.
    work_turn: tokio::sync::Mutex<()>,
    /// A task from the main computer was answered, stopped or ended.
    requests_changed: tokio::sync::Notify,
    /// Tasks from the main computer this process looks after.
    working: Mutex<HashSet<LeaseId>>,
}

/// Until dropped, this process looks after the task.
struct WorkingOn<'a> {
    bridge: &'a Bridge,
    id: LeaseId,
}

impl Drop for WorkingOn<'_> {
    fn drop(&mut self) {
        self.bridge.working_set().remove(&self.id);
    }
}

#[derive(Default)]
struct Parts {
    engine: Option<Arc<Engine>>,
    listening: Option<Listening>,
    dialing: Option<Dialing>,
    problem: Option<BridgeProblem>,
    main_problem: Option<MainProblem>,
    /// The code that is out, by its id. The code itself is shown once.
    code: Option<(String, chrono::DateTime<chrono::Utc>)>,
    /// Check numbers of pairings waiting for the owner; slow to compute.
    numbers: HashMap<DeviceId, String>,
}

impl Bridge {
    fn parts(&self) -> MutexGuard<'_, Parts> {
        self.parts.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn working_set(&self) -> MutexGuard<'_, HashSet<LeaseId>> {
        self.working.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn working(&self, id: LeaseId) -> WorkingOn<'_> {
        self.working_set().insert(id);
        WorkingOn { bridge: self, id }
    }

    fn is_working(&self, id: LeaseId) -> bool {
        self.working_set().contains(&id)
    }

    fn engine_if_built(&self) -> Option<Arc<Engine>> {
        self.parts().engine.clone()
    }

    /// Close the port and every connection, without waiting for anything.
    /// `halt`: for the emergency stop, which leaves the connections of the
    /// other computers up just long enough to tell them to stop.
    fn shut(&self, halt: bool) {
        let mut parts = self.parts();
        parts.listening = None;
        parts.dialing = None;
        parts.code = None;
        if let Some(engine) = &parts.engine {
            if halt {
                engine.hub.stop_now();
            } else {
                engine.hub.switch_off();
            }
            engine.node.stop_now();
        }
    }
}

/// Both sides of the Bridge on this computer, built at first use. Neither
/// connects or listens by itself.
struct Engine {
    identity: DeviceIdentity,
    hub: BridgeHub,
    node: BridgeNode,
    /// Tasks of this computer given to others.
    work: RemoteWork,
    followers: Vec<AbortHandle>,
}

impl Drop for Engine {
    fn drop(&mut self) {
        for follower in &self.followers {
            follower.abort();
        }
    }
}

struct Listening {
    address: SocketAddr,
    listener: Arc<NoiseTcpListener>,
    serving: AbortHandle,
}

impl Drop for Listening {
    fn drop(&mut self) {
        self.listener.shutdown();
        self.serving.abort();
    }
}

/// The connection to the main computer, kept up until dropped.
struct Dialing {
    main: DeviceId,
    stop: CancelHandle,
    task: AbortHandle,
}

impl Drop for Dialing {
    fn drop(&mut self) {
        self.stop.cancel();
        self.task.abort();
    }
}

/// The Bridge's private key in the application's credential store.
struct Keys(Arc<dyn SecretStore>);

impl KeyStore for Keys {
    fn load(&self, reference: &str) -> BridgeResult<Option<Vec<u8>>> {
        let stored = self.0.get(reference).map_err(key_error)?;
        stored
            .map(|hex| {
                HEXLOWER
                    .decode(hex.as_bytes())
                    .map_err(|_| BridgeError::KeyStore("the saved key is not readable".into()))
            })
            .transpose()
    }

    fn store(&self, reference: &str, key: &[u8]) -> BridgeResult<()> {
        self.0
            .set(reference, &HEXLOWER.encode(key))
            .map_err(key_error)
    }

    fn delete(&self, reference: &str) -> BridgeResult<()> {
        self.0.delete(reference).map_err(key_error)
    }
}

fn key_error(e: aai_gateway::SecretError) -> BridgeError {
    BridgeError::KeyStore(e.to_string())
}

/// What other computers see this one as.
fn computer_name() -> String {
    std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .ok()
        .map(|n| n.trim().chars().take(64).collect::<String>())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| "AmericanAI".into())
}
