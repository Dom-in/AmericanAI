//! The external-agent services kept on `AppCore`: the one runner (it holds
//! the per-login concurrency counts), the sign-in windows opened here, and
//! the cancellation of external runs in flight.

use super::{ExtRunInput, Waiting, gate};
use crate::thinking::{ThinkingScope, ThinkingStore};
use aai_core::id::{CompanyId, EmployeeId};
use aai_core::{CoreError, CoreResult};
use aai_extagent::chat::{ChatOutcome, ChatRequest, TextSink};
use aai_extagent::{
    CancellationToken, ExtAgentError, ExtAgentStore, ExtResult, ExternalAgentRunner, LaunchContext,
    PermissionBroker, RunOutcome, RunRequest, TerminalHandle,
};
use aai_gateway::SecretStore;
use aai_org::OrgService;
use aai_storage::Db;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

/// One external run or chat answer in flight.
struct InFlight {
    company: CompanyId,
    employee: EmployeeId,
    /// A task, which may change files; a chat answer cannot.
    task: bool,
    cancel: CancellationToken,
    /// The external agent it runs on.
    agent: String,
}

/// Work in flight, as [`ExtAgents::running_in`] lists it.
pub(crate) struct Running {
    pub employee: EmployeeId,
    pub task: bool,
    pub cancel: CancellationToken,
}

/// The external-agent services kept for the app's lifetime.
#[derive(Clone)]
pub struct ExtAgents {
    pub store: ExtAgentStore,
    db: Db,
    /// Agents waiting for the owner's answer (shared with the permission tool).
    pub(super) waiting: Waiting,
    /// One runner: it holds the per-login concurrency counts.
    pub runner: Arc<ExternalAgentRunner>,
    terminals: Arc<Mutex<Vec<TerminalHandle>>>,
    /// External runs in flight, by launch ref.
    runs: Arc<Mutex<HashMap<String, InFlight>>>,
    pub(super) sign_ins: super::sign_in::SignIns,
}

impl ExtAgents {
    pub(crate) fn new(
        db: &Db,
        org: OrgService,
        budget: aai_budget::BudgetGate,
        emergency_stop: Arc<AtomicBool>,
        secrets: Arc<dyn SecretStore>,
        waiting: Waiting,
        accounts_dir: PathBuf,
    ) -> Self {
        let store = ExtAgentStore::new(db.clone()).with_accounts_dir(accounts_dir);
        let gate = gate::AppLaunchGate {
            db: db.clone(),
            org,
            budget,
            emergency_stop,
        };
        Self {
            runner: Arc::new(ExternalAgentRunner::new(
                store.clone(),
                Arc::new(gate),
                secrets,
            )),
            store,
            db: db.clone(),
            waiting,
            terminals: Arc::default(),
            runs: Arc::default(),
            sign_ins: Default::default(),
        }
    }

    /// Emergency stop: cancel every external run and close every window opened here.
    pub fn stop_all(&self) {
        self.sign_ins.halt_all();
        match self.runs.lock() {
            Ok(runs) => runs.values().for_each(|r| r.cancel.cancel()),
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

    /// The employees with external work in flight in `company`, each with
    /// the cancellation of that work.
    pub(crate) fn running_in(&self, company: CompanyId) -> Vec<Running> {
        match self.runs.lock() {
            Ok(runs) => runs
                .values()
                .filter(|r| r.company == company)
                .map(|r| Running {
                    employee: r.employee,
                    task: r.task,
                    cancel: r.cancel.clone(),
                })
                .collect(),
            Err(_) => {
                tracing::error!("external run list poisoned; runs not checked");
                Vec::new()
            }
        }
    }

    /// Whether work or a chat answer is running on `agent`. A list that
    /// cannot be read counts as running.
    pub(super) fn is_working(&self, agent: &str) -> bool {
        self.runs
            .lock()
            .map_or(true, |runs| runs.values().any(|r| r.agent == agent))
    }

    /// Whether external work or a chat answer is in flight.
    pub(crate) fn any_running(&self) -> bool {
        match self.runs.lock() {
            Ok(runs) => !runs.is_empty(),
            Err(_) => {
                tracing::error!("external run list poisoned; assuming something runs");
                true
            }
        }
    }

    /// Whether a vendor's program is signing in, or out of a removed account.
    pub(crate) fn any_sign_in(&self) -> bool {
        self.sign_ins.any_running()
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

    /// Launch one run through the runner's gate, cancellable by `cancel` and
    /// by the emergency stop while it is in flight.
    pub(crate) async fn run(
        &self,
        input: ExtRunInput,
        stopped: bool,
        cancel: &CancellationToken,
    ) -> CoreResult<RunOutcome> {
        if stopped {
            return Ok(RunOutcome::Denied {
                reason: "the emergency stop is engaged".into(),
            });
        }
        let cancel = cancel.child_token();
        self.track_run(
            &input.launch_ref,
            (input.company, input.employee),
            &input.spec_id,
            true,
            &cancel,
        )?;
        let launch_ref = input.launch_ref.clone();
        let agent = input.spec_id.clone();
        let effort = ThinkingStore::new(self.db.pool().clone())
            .get(ThinkingScope::Employee(input.employee))
            .await?;
        let permissions = input.permissions;
        let outcome = self
            .runner
            .run(RunRequest {
                context: LaunchContext {
                    company: input.company,
                    employee: input.employee,
                    launch_ref: input.launch_ref,
                    repository: input.repository,
                    own_folder: input.own_folder,
                },
                spec_id: input.spec_id,
                worktree: input.worktree,
                prompt: input.prompt,
                model: None,
                effort,
                base_ref: input.base_ref,
                cancel,
                permissions: permissions.clone().map(|p| p as Arc<dyn PermissionBroker>),
            })
            .await;
        if let Some(p) = &permissions {
            p.close().await;
        }
        self.untrack_run(&launch_ref);
        let outcome = outcome?;
        if let RunOutcome::Finished(report) = &outcome
            && let Err(e) =
                super::usage::record(&self.db, &agent, super::usage::from_report(report)).await
        {
            tracing::warn!(agent = %agent, error = %e, "the usage the CLI reported could not be kept");
        }
        Ok(outcome)
    }

    /// Answer one chat message (`aai_extagent::chat`). The caller's cancel
    /// and the emergency stop both end it.
    pub(crate) async fn chat(
        &self,
        mut req: ChatRequest,
        on_text: TextSink,
    ) -> ExtResult<ChatOutcome> {
        let cancel = req.cancel.child_token();
        req.cancel = cancel.clone();
        let agent = req.spec_id.clone();
        // Listed before the gate is asked: a stop engaged in between is seen
        // by one of the two.
        let run = format!("chat-{}", uuid::Uuid::now_v7());
        self.track_run(&run, (req.company, req.employee), &agent, false, &cancel)
            .map_err(|e| ExtAgentError::ProcessControl(e.to_string()))?;
        let outcome = self.runner.chat(req, on_text).await;
        self.untrack_run(&run);
        let outcome = outcome?;
        if let ChatOutcome::Ended(report) = &outcome
            && let Err(e) =
                super::usage::record(&self.db, &agent, super::usage::from_chat(report)).await
        {
            tracing::warn!(agent = %agent, error = %e, "the usage the CLI reported could not be kept");
        }
        Ok(outcome)
    }

    fn track_run(
        &self,
        launch_ref: &str,
        (company, employee): (CompanyId, EmployeeId),
        agent: &str,
        task: bool,
        cancel: &CancellationToken,
    ) -> CoreResult<()> {
        self.runs
            .lock()
            .map_err(|_| CoreError::Internal("external run list poisoned".into()))?
            .insert(
                launch_ref.to_string(),
                InFlight {
                    company,
                    employee,
                    task,
                    cancel: cancel.clone(),
                    agent: agent.to_string(),
                },
            );
        Ok(())
    }

    fn untrack_run(&self, launch_ref: &str) {
        match self.runs.lock() {
            Ok(mut runs) => {
                runs.remove(launch_ref);
            }
            Err(_) => tracing::error!("external run list poisoned; finished run not removed"),
        }
    }
}
