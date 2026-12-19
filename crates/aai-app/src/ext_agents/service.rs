//! The external-agent services kept on `AppCore`: the one runner (it holds
//! the per-login concurrency counts), the sign-in windows opened here, and
//! the cancellation of external runs in flight.

use super::gate;
use aai_core::{CoreError, CoreResult};
use aai_extagent::{CancellationToken, ExtAgentStore, ExternalAgentRunner, TerminalHandle};
use aai_gateway::SecretStore;
use aai_org::OrgService;
use aai_storage::Db;
use std::collections::HashMap;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

/// The external-agent services kept for the app's lifetime.
#[derive(Clone)]
pub struct ExtAgents {
    pub store: ExtAgentStore,
    /// One runner: it holds the per-login concurrency counts.
    pub runner: Arc<ExternalAgentRunner>,
    terminals: Arc<Mutex<Vec<TerminalHandle>>>,
    /// Cancellation of external runs in flight, by launch ref.
    runs: Arc<Mutex<HashMap<String, CancellationToken>>>,
}

impl ExtAgents {
    pub(crate) fn new(
        db: &Db,
        org: OrgService,
        emergency_stop: Arc<AtomicBool>,
        secrets: Arc<dyn SecretStore>,
    ) -> Self {
        let store = ExtAgentStore::new(db.clone());
        let gate = gate::AppLaunchGate {
            db: db.clone(),
            org,
            emergency_stop,
        };
        Self {
            runner: Arc::new(ExternalAgentRunner::new(
                store.clone(),
                Arc::new(gate),
                secrets,
            )),
            store,
            terminals: Arc::default(),
            runs: Arc::default(),
        }
    }

    /// Emergency stop: cancel every external run and close every window opened here.
    pub fn stop_all(&self) {
        match self.runs.lock() {
            Ok(runs) => runs.values().for_each(CancellationToken::cancel),
            Err(_) => tracing::error!("external run list poisoned; runs not cancelled"),
        }
        match self.terminals.lock() {
            Ok(mut t) => {
                t.iter_mut().for_each(TerminalHandle::terminate);
                t.clear();
            }
            Err(_) => tracing::error!("terminal list poisoned; windows not closed"),
        }
    }

    /// Keep a window until it closes; drop the ones already closed.
    pub(super) fn keep_window(&self, handle: TerminalHandle) -> CoreResult<()> {
        let mut t = self
            .terminals
            .lock()
            .map_err(|_| CoreError::Internal("terminal list poisoned".into()))?;
        t.retain_mut(|h| match h.finished() {
            Ok(done) => !done,
            Err(e) => {
                tracing::warn!(error = %e, "could not check a terminal window; keeping it");
                true
            }
        });
        t.push(handle);
        Ok(())
    }

    pub(super) fn track_run(&self, launch_ref: &str, cancel: &CancellationToken) -> CoreResult<()> {
        self.runs
            .lock()
            .map_err(|_| CoreError::Internal("external run list poisoned".into()))?
            .insert(launch_ref.to_string(), cancel.clone());
        Ok(())
    }

    pub(super) fn untrack_run(&self, launch_ref: &str) {
        match self.runs.lock() {
            Ok(mut runs) => {
                runs.remove(launch_ref);
            }
            Err(_) => tracing::error!("external run list poisoned; finished run not removed"),
        }
    }
}
