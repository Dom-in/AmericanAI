//! The run loop.
//!
//! Invariants this module upholds:
//! 1. State is persisted after every step. Stopping the process at any point
//!    loses at most the step in flight.
//! 2. A handover report is persisted BEFORE a replacement model is chosen.
//! 3. A tool call is recorded before it runs. A call that already finished is
//!    never run again; a call with an unknown outcome is never re-run blindly
//!    unless it is read-only.
//! 4. A run stays on its current model until that model fails in a way that
//!    retrying will not fix.
//! 5. Every loop is bounded (steps, switches).
//! 6. A call held for a person's approval stops the run in
//!    `WaitingForApproval` before the model sees anything. The run resumes at
//!    that exact call once the decision is known ([`Engine::resolve_approval`],
//!    or [`ToolExecutor::approval_resolution`] as a fallback); the held call
//!    itself is never executed by the engine again.

use crate::RuntimeError;
use crate::context::{self, BLOCKER_TOOL, ContextBudget, PROGRESS_TOOL, build_request};
use crate::handover::{HandoverReason, HandoverReport};
use crate::model::{FailureKind, ModelClient, ModelFailure, ModelNeeds, ModelRef};
use crate::state::{AgentIdentity, AwaitedApproval, Run, RunState};
use crate::status::AgentStatus;
use crate::store::{ExecutionStatus, RunStore, ToolExecution};
use crate::tools::{ApprovalResolution, ToolEffect, ToolExecutor, ToolOutput};
use aai_core::id::{CompanyId, EmployeeId, RunId, TaskId};
use aai_core::{Event, EventBus, EventKind};
use aai_gateway::{CallContext, ContentPart, Message, Role};
use serde_json::json;
use std::collections::HashSet;
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Debug, Clone, Copy)]
pub struct EngineConfig {
    /// Total model turns a run may take before it is failed as a runaway.
    pub max_steps: u32,
    /// Model switches allowed within one call to `run` before giving up and waiting.
    pub max_switches_per_activation: u32,
    pub budget: ContextBudget,
}

impl Default for EngineConfig {
    fn default() -> Self {
        Self {
            max_steps: 60,
            max_switches_per_activation: 8,
            budget: ContextBudget::default(),
        }
    }
}

/// Lets the application pause work: emergency stop, paused company,
/// department, project or individual agent. Checked between steps. A tool
/// call in flight is cut off only by the tool layer cancelling it (emergency
/// stop, or Stop on the run): it returns [`ToolOutput::cancelled`], is
/// recorded as [`ExecutionStatus::Cancelled`], and the run pauses.
pub trait RunControl: Send + Sync {
    /// `Some(reason)` if this run must pause now.
    fn should_pause(&self, run: &Run) -> Option<String>;
}

impl<F: Fn(&Run) -> Option<String> + Send + Sync> RunControl for F {
    fn should_pause(&self, run: &Run) -> Option<String> {
        self(run)
    }
}

#[derive(Debug, Clone)]
pub struct StartRun {
    pub employee_id: EmployeeId,
    pub company_id: Option<CompanyId>,
    pub task_id: Option<TaskId>,
    pub objective: String,
    pub identity: AgentIdentity,
    pub needs: ModelNeeds,
}

#[derive(Debug, Clone)]
pub struct RunReport {
    pub run: Run,
    /// Model changes made during this activation: (from, to).
    pub switches: Vec<(Option<ModelRef>, ModelRef)>,
    pub handovers: usize,
}

#[derive(Clone)]
pub struct Engine {
    store: RunStore,
    bus: EventBus,
    models: Arc<dyn ModelClient>,
    tools: Arc<dyn ToolExecutor>,
    control: Arc<dyn RunControl>,
    cfg: EngineConfig,
    executing: Arc<Mutex<HashSet<RunId>>>,
}

/// Releases the per-run execution guard when the activation ends, however it ends.
struct Guard {
    set: Arc<Mutex<HashSet<RunId>>>,
    id: RunId,
}

impl Drop for Guard {
    fn drop(&mut self) {
        if let Ok(mut s) = self.set.lock() {
            s.remove(&self.id);
        }
    }
}

#[derive(Default)]
struct Activation {
    exclude: Vec<ModelRef>,
    switches: Vec<(Option<ModelRef>, ModelRef)>,
    handovers: usize,
    /// Shortest provider-requested wait among the failures of this activation.
    retry_after: Option<Duration>,
}

fn shortest(a: Option<Duration>, b: Option<Duration>) -> Option<Duration> {
    match (a, b) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    }
}

/// How settling one tool call left the run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Settled {
    /// Carry on with the next call or step.
    Continue,
    /// The run has stopped (blocker reported, or held for approval).
    Stop,
    /// The call was cancelled while it ran (emergency stop or Stop). The run
    /// must not carry on with the model's plan: it pauses.
    Cancelled,
}

fn exec_status(out: &ToolOutput) -> ExecutionStatus {
    if out.cancelled {
        ExecutionStatus::Cancelled
    } else if out.is_error {
        ExecutionStatus::Failed
    } else {
        ExecutionStatus::Succeeded
    }
}

impl Engine {
    pub fn new(
        db: &aai_storage::Db,
        bus: EventBus,
        models: Arc<dyn ModelClient>,
        tools: Arc<dyn ToolExecutor>,
        control: Arc<dyn RunControl>,
        cfg: EngineConfig,
    ) -> Self {
        Self {
            store: RunStore::new(db),
            bus,
            models,
            tools,
            control,
            cfg,
            executing: Arc::default(),
        }
    }

    pub fn store(&self) -> &RunStore {
        &self.store
    }

    /// Create a run. Nothing executes until `run` is called.
    pub async fn start(&self, s: StartRun) -> Result<Run, RuntimeError> {
        let now = aai_core::now();
        let run = Run {
            id: RunId::new(),
            employee_id: s.employee_id,
            company_id: s.company_id,
            task_id: s.task_id,
            status: AgentStatus::Available,
            objective: s.objective,
            state: RunState {
                identity: s.identity,
                needs: s.needs,
                ..Default::default()
            },
            created_at: now,
            updated_at: now,
            finished_at: None,
        };
        self.store.insert(&run).await?;
        self.store
            .append_message(
                run.id,
                &Message::user("Begin working on the objective. Record your progress as you go."),
            )
            .await?;
        Ok(run)
    }

    /// Drive a run until it completes, fails, blocks, pauses or has to wait.
    /// Safe to call again later: it continues from the last checkpoint.
    pub async fn run(&self, id: RunId) -> Result<RunReport, RuntimeError> {
        let _guard = {
            let mut set = self
                .executing
                .lock()
                .map_err(|_| RuntimeError::Corrupt("execution guard poisoned".into()))?;
            if !set.insert(id) {
                return Err(RuntimeError::AlreadyRunning(id));
            }
            Guard {
                set: self.executing.clone(),
                id,
            }
        };
        let mut run = self.store.get(id).await?;
        let mut act = Activation::default();
        if run.status.is_terminal() {
            return Ok(report(run, act));
        }
        // Held for a person's decision: nothing to do until it is made.
        if run.status == AgentStatus::WaitingForApproval && !self.approval_decided(&run).await? {
            return Ok(report(run, act));
        }

        // A run found mid-execution was interrupted without `recover_interrupted`
        // having been called (e.g. a direct resume). Reconcile it the same way.
        if run.status.is_active() && run.status != AgentStatus::Recovering {
            self.reconcile_interrupted(&mut run).await?;
            act.handovers += 1;
        }
        let resumed = run.state.steps > 0 || run.status != AgentStatus::Available;
        run.state.retry_at = None;
        self.set_status(&mut run, AgentStatus::Working, None)
            .await?;
        self.publish(
            if resumed {
                EventKind::AgentResumed
            } else {
                EventKind::AgentStarted
            },
            format!(
                "{} {} work: {}",
                run.state.identity.name,
                if resumed { "resumed" } else { "started" },
                short(&run.objective)
            ),
            &run,
            json!({}),
        );

        loop {
            if let Some(reason) = self.control.should_pause(&run) {
                self.pause(&mut run, reason, &mut act).await?;
                break;
            }

            // Finish any tool calls the last assistant message asked for.
            let transcript = self.store.messages(run.id).await?;
            let pending = pending_calls(&transcript);
            if !pending.is_empty() {
                let mut settled = Settled::Continue;
                for (call_id, name, args) in pending {
                    settled = self.settle_call(&mut run, &call_id, &name, &args).await?;
                    if settled != Settled::Continue {
                        break;
                    }
                }
                match settled {
                    Settled::Continue => continue,
                    Settled::Stop => break,
                    // A person cancelled the call: stop here, whatever the
                    // control says now, rather than let the model carry on.
                    Settled::Cancelled => {
                        let reason = self
                            .control
                            .should_pause(&run)
                            .unwrap_or_else(|| "a running tool call was cancelled".to_string());
                        self.pause(&mut run, reason, &mut act).await?;
                        break;
                    }
                }
            }

            if run.state.steps >= self.cfg.max_steps {
                let reason = format!(
                    "step limit of {} reached without completing",
                    self.cfg.max_steps
                );
                self.fail(&mut run, &reason).await?;
                break;
            }

            // Make sure a model is serving the run.
            let tools = self.tool_specs(&run);
            let estimate = build_request(&run, &transcript, tools.clone(), None, self.cfg.budget)
                .0
                .estimate_tokens();
            if run.state.current_model.is_none() {
                match self
                    .models
                    .select(&run.state.needs, estimate, &act.exclude)
                    .await
                {
                    Ok(m) => {
                        run.state.current_model = Some(m);
                        self.store.save(&mut run).await?;
                    }
                    Err(f) => {
                        self.wait_for_resources(&mut run, &f, &act).await?;
                        break;
                    }
                }
            }
            let Some(model) = run.state.current_model.clone() else {
                continue;
            };

            let handover = if run.state.pending_handover {
                self.store.handovers(run.id).await?.pop()
            } else {
                None
            };
            let (req, _omitted) =
                build_request(&run, &transcript, tools, handover.as_ref(), self.cfg.budget);
            let ctx = CallContext {
                employee_id: Some(run.employee_id),
                task_id: run.task_id,
                purpose: Some(
                    run.state
                        .needs
                        .task_kind
                        .clone()
                        .unwrap_or_else(|| "agent_run".into()),
                ),
            };

            match self.models.call(&model, &req, &ctx).await {
                Ok(resp) => {
                    self.store.append_message(run.id, &resp.message).await?;
                    run.state.steps += 1;
                    run.state.pending_handover = false;
                    run.state.input_tokens += u64::from(resp.usage.input_tokens.unwrap_or(0));
                    run.state.output_tokens += u64::from(resp.usage.output_tokens.unwrap_or(0));
                    if resp.tool_calls().next().is_none() {
                        run.state.result = Some(resp.text());
                        run.state.last_completed_action = Some("Delivered the final result".into());
                        self.set_status(&mut run, AgentStatus::Completed, None)
                            .await?;
                        self.publish(
                            EventKind::AgentCompleted,
                            format!("{} completed: {}", run.state.identity.name, short(&run.objective)),
                            &run,
                            json!({"steps": run.state.steps, "model_switches": run.state.model_switches}),
                        );
                        break;
                    }
                    self.store.save(&mut run).await?;
                }
                Err(f) if f.kind == FailureKind::Fatal => {
                    self.fail(&mut run, &format!("model request rejected: {}", f.message))
                        .await?;
                    break;
                }
                Err(f) => {
                    act.retry_after = shortest(act.retry_after, f.retry_after);
                    if act.switches.len() as u32 >= self.cfg.max_switches_per_activation {
                        self.wait_for_resources(
                            &mut run,
                            &ModelFailure::new(
                                FailureKind::NoRoute,
                                "switch_limit",
                                format!("every candidate model failed; last error: {}", f.message),
                            ),
                            &act,
                        )
                        .await?;
                        break;
                    }
                    let reason = match f.kind {
                        // Only limits are usage limits; a revoked key or missing
                        // credential makes the account unavailable for another reason.
                        FailureKind::AccountUnavailable
                            if matches!(
                                f.code.as_str(),
                                "rate_limited" | "quota_exhausted" | "budget_exceeded"
                            ) =>
                        {
                            HandoverReason::UsageLimit {
                                detail: f.message.clone(),
                            }
                        }
                        FailureKind::ModelIncompatible => HandoverReason::ModelIncompatible {
                            detail: f.message.clone(),
                        },
                        _ => HandoverReason::ProviderUnavailable {
                            detail: f.message.clone(),
                        },
                    };
                    if !self
                        .switch_model(&mut run, reason, &f, estimate, &mut act)
                        .await?
                    {
                        break;
                    }
                }
            }
        }
        Ok(report(run, act))
    }

    /// Call once at startup. Every run that was mid-execution when the process
    /// stopped is reconciled: unfinished tool calls are marked uncertain and a
    /// handover report is written. The runs are returned so the application
    /// can resume them with `run`.
    pub async fn recover_interrupted(&self) -> Result<Vec<Run>, RuntimeError> {
        let mut out = Vec::new();
        for mut run in self.store.list_by_statuses(ACTIVE).await? {
            self.reconcile_interrupted(&mut run).await?;
            out.push(run);
        }
        Ok(out)
    }

    /// Runs that are waiting for a model and may be retried now.
    pub async fn waiting_for_resources(&self) -> Result<Vec<Run>, RuntimeError> {
        self.store
            .list_by_statuses(&[AgentStatus::WaitingForResources])
            .await
    }

    /// Runs holding a tool call for a person's decision.
    pub async fn waiting_for_approval(&self) -> Result<Vec<Run>, RuntimeError> {
        self.store
            .list_by_statuses(&[AgentStatus::WaitingForApproval])
            .await
    }

    /// Whether an activation of this run is executing in this process now.
    pub fn is_executing(&self, id: RunId) -> bool {
        self.executing
            .lock()
            .map(|s| s.contains(&id))
            .unwrap_or(false)
    }

    /// Whether calling `run` would make progress on a run held for approval:
    /// true unless its held call is still undecided. Always true for a run
    /// that is not holding a call.
    pub async fn approval_decided(&self, run: &Run) -> Result<bool, RuntimeError> {
        if run.status != AgentStatus::WaitingForApproval {
            return Ok(true);
        }
        let Some(awaited) = &run.state.awaiting_approval else {
            return Ok(true);
        };
        if self
            .store
            .held_execution(run.id, &awaited.approval_id)
            .await?
            .is_none()
        {
            return Ok(true);
        }
        Ok(self
            .tools
            .approval_resolution(run, &awaited.approval_id)
            .await
            .is_some())
    }

    /// Apply a person's decision on a call the run holds for approval.
    ///
    /// `Approved` carries the real output of the approved call, which the
    /// approval layer has run exactly once; `Rejected` tells the model the call
    /// was refused and why. The decision is recorded against the held call's
    /// execution record, so it is safe while an activation of the run is in
    /// flight, and is applied at most once. Nothing runs here: call
    /// [`Engine::run`] afterwards (directly or through the dispatcher) and the
    /// run continues from exactly that call, the model receiving the decision
    /// as that call's result.
    ///
    /// Fails with `NotAwaitingApproval` when the run holds no undecided call
    /// for this approval (never held, already resolved, or the run ended).
    pub async fn resolve_approval(
        &self,
        run_id: RunId,
        approval_id: &str,
        decision: ApprovalResolution,
    ) -> Result<(), RuntimeError> {
        let not_awaiting = || RuntimeError::NotAwaitingApproval {
            run: run_id,
            approval: approval_id.to_string(),
        };
        let run = self.store.get(run_id).await?;
        if run.status.is_terminal() {
            return Err(not_awaiting());
        }
        let held = self
            .store
            .held_execution(run_id, approval_id)
            .await?
            .ok_or_else(not_awaiting)?;
        let approved = matches!(decision, ApprovalResolution::Approved { .. });
        let out = decision.into_output(&held.tool);
        if !self
            .store
            .resolve_held_execution(run_id, &held.call_id, exec_status(&out), &out)
            .await?
        {
            return Err(not_awaiting());
        }
        self.publish(
            EventKind::AgentStatusChanged,
            format!("{}'s held `{}` call was {}", run.state.identity.name, held.tool, if approved { "approved" } else { "rejected" }),
            &run,
            json!({"status": run.status, "approval_id": approval_id, "call_id": held.call_id, "approved": approved}),
        );
        Ok(())
    }

    // ---- internals ------------------------------------------------------

    async fn reconcile_interrupted(&self, run: &mut Run) -> Result<(), RuntimeError> {
        let uncertain = self.store.mark_started_uncertain(run.id).await?;
        run.status = AgentStatus::Recovering;
        run.state.status_reason = Some("interrupted; resuming from the last checkpoint".into());
        let mut act = Activation::default();
        self.write_handover(run, HandoverReason::Interrupted, &mut act)
            .await?;
        self.store.save(run).await?;
        self.publish(
            EventKind::AgentRecovered,
            format!(
                "{} was interrupted and is ready to resume from its last checkpoint",
                run.state.identity.name
            ),
            run,
            json!({"uncertain_operations": uncertain, "steps": run.state.steps}),
        );
        Ok(())
    }

    fn tool_specs(&self, run: &Run) -> Vec<aai_gateway::ToolSpec> {
        if !run.state.needs.tools {
            return vec![];
        }
        let mut specs = context::builtin_tools();
        specs.extend(self.tools.specs(run));
        specs
    }

    /// Pause the run: handover report first, then the status and the event.
    async fn pause(
        &self,
        run: &mut Run,
        reason: String,
        act: &mut Activation,
    ) -> Result<(), RuntimeError> {
        self.write_handover(run, HandoverReason::Paused, act)
            .await?;
        self.set_status(run, AgentStatus::Paused, Some(reason.clone()))
            .await?;
        self.publish(
            EventKind::AgentPaused,
            format!("{} paused: {reason}", run.state.identity.name),
            run,
            json!({"reason": reason}),
        );
        Ok(())
    }

    async fn write_handover(
        &self,
        run: &mut Run,
        reason: HandoverReason,
        act: &mut Activation,
    ) -> Result<HandoverReport, RuntimeError> {
        let execs = self.store.executions(run.id).await?;
        let count = self.store.message_count(run.id).await?;
        let h = HandoverReport::build(run, reason, &execs, count);
        self.store.save_handover(&h).await?;
        run.state.pending_handover = true;
        self.store.save(run).await?;
        act.handovers += 1;
        self.publish(
            EventKind::AgentHandover,
            format!("{} created a handover report ({})", run.state.identity.name, h.reason.summary()),
            run,
            json!({"reason": h.reason, "from_model": h.from_model, "last_completed_action": h.last_completed_action,
                   "next_recommended_action": h.next_recommended_action, "uncertain_operations": h.uncertain_operations.len()}),
        );
        Ok(h)
    }

    /// Returns whether a replacement model is now serving the run.
    async fn switch_model(
        &self,
        run: &mut Run,
        reason: HandoverReason,
        cause: &ModelFailure,
        estimate: u32,
        act: &mut Activation,
    ) -> Result<bool, RuntimeError> {
        // Persist the handover first: if anything below fails, the work is still safe.
        let h = self.write_handover(run, reason, act).await?;
        let from = run.state.current_model.take();
        if let Some(m) = &from {
            act.exclude.push(m.clone());
        }
        self.set_status(run, AgentStatus::SwitchingModel, Some(h.reason.summary()))
            .await?;
        match self
            .models
            .select(&run.state.needs, estimate, &act.exclude)
            .await
        {
            Ok(to) => {
                run.state.current_model = Some(to.clone());
                run.state.model_switches += 1;
                self.store.save(run).await?;
                self.publish(
                    EventKind::AgentModelSwitched,
                    format!(
                        "{} switched from {} to {} ({})",
                        run.state.identity.name,
                        from.as_ref()
                            .map_or_else(|| "no model".to_string(), ModelRef::label),
                        to.label(),
                        cause.code
                    ),
                    run,
                    json!({"from": from, "to": to, "reason": h.reason, "error_code": cause.code}),
                );
                act.switches.push((from, to));
                self.set_status(run, AgentStatus::Working, None).await?;
                Ok(true)
            }
            Err(f) => {
                self.wait_for_resources(run, &f, act).await?;
                Ok(false)
            }
        }
    }

    async fn wait_for_resources(
        &self,
        run: &mut Run,
        f: &ModelFailure,
        act: &Activation,
    ) -> Result<(), RuntimeError> {
        run.state.current_model = None;
        // Any one model coming back is enough, so the earliest known time counts.
        run.state.retry_at = shortest(f.retry_after, act.retry_after)
            .and_then(|d| chrono::Duration::from_std(d).ok())
            .and_then(|d| aai_core::now().checked_add_signed(d));
        self.set_status(
            run,
            AgentStatus::WaitingForResources,
            Some(f.message.clone()),
        )
        .await
    }

    /// Stop the run until a person decides on the held call.
    async fn await_approval(
        &self,
        run: &mut Run,
        call_id: &str,
        tool: &str,
        approval_id: String,
    ) -> Result<(), RuntimeError> {
        let reason = format!("waiting for a person to approve `{tool}` (approval {approval_id})");
        run.state.awaiting_approval = Some(AwaitedApproval {
            approval_id,
            call_id: call_id.to_string(),
            tool: tool.to_string(),
            since: aai_core::now(),
        });
        self.set_status(run, AgentStatus::WaitingForApproval, Some(reason))
            .await
    }

    /// The outcome of a call that was held for approval, once decided. `None`:
    /// still undecided, and the run now waits for it.
    async fn decided_output(
        &self,
        run: &mut Run,
        call_id: &str,
        name: &str,
        held: Option<ToolOutput>,
    ) -> Result<Option<ToolOutput>, RuntimeError> {
        let approval_id = held.and_then(|o| o.held_for_approval).unwrap_or_default();
        let Some(decision) = self.tools.approval_resolution(run, &approval_id).await else {
            self.await_approval(run, call_id, name, approval_id).await?;
            return Ok(None);
        };
        let out = decision.into_output(name);
        if self
            .store
            .resolve_held_execution(run.id, call_id, exec_status(&out), &out)
            .await?
        {
            return Ok(Some(out));
        }
        // `resolve_approval` recorded the decision first: its outcome stands.
        match self.store.execution(run.id, call_id).await? {
            Some(ToolExecution {
                status: ExecutionStatus::Succeeded | ExecutionStatus::Failed,
                result: Some(recorded),
                ..
            }) => Ok(Some(recorded)),
            _ => Ok(Some(out)),
        }
    }

    async fn fail(&self, run: &mut Run, reason: &str) -> Result<(), RuntimeError> {
        self.set_status(run, AgentStatus::Failed, Some(reason.to_string()))
            .await?;
        self.publish(
            EventKind::AgentFailed,
            format!("{} failed: {reason}", run.state.identity.name),
            run,
            json!({"reason": reason}),
        );
        Ok(())
    }

    async fn set_status(
        &self,
        run: &mut Run,
        status: AgentStatus,
        reason: Option<String>,
    ) -> Result<(), RuntimeError> {
        let changed = run.status != status;
        run.status = status;
        run.state.status_reason = reason;
        self.store.save(run).await?;
        if changed {
            self.publish(
                EventKind::AgentStatusChanged,
                format!(
                    "{} is now {}",
                    run.state.identity.name,
                    status_label(status)
                ),
                run,
                json!({"status": status, "reason": run.state.status_reason}),
            );
        }
        Ok(())
    }

    fn publish(&self, kind: EventKind, summary: String, run: &Run, mut extra: serde_json::Value) {
        if let Some(o) = extra.as_object_mut() {
            o.insert("run_id".into(), json!(run.id));
            o.insert("employee_id".into(), json!(run.employee_id));
            o.insert("company_id".into(), json!(run.company_id));
            o.insert("task_id".into(), json!(run.task_id));
            o.insert("model".into(), json!(run.state.current_model));
        }
        self.bus.publish(Event::new(kind, summary, extra));
    }

    /// Resolve one tool call and append its result to the transcript, and
    /// say whether the run carries on, has stopped (the agent reported a
    /// blocker, or the call is held for approval), or must pause because the
    /// call was cancelled while it ran.
    async fn settle_call(
        &self,
        run: &mut Run,
        call_id: &str,
        name: &str,
        args: &serde_json::Value,
    ) -> Result<Settled, RuntimeError> {
        if name == PROGRESS_TOOL {
            let activity = apply_progress(run, args);
            self.store
                .append_message(
                    run.id,
                    &Message::tool_result(call_id, "Progress saved.", false),
                )
                .await?;
            match activity {
                Some(status) if status != run.status => self.set_status(run, status, None).await?,
                _ => self.store.save(run).await?,
            }
            return Ok(Settled::Continue);
        }
        if name == BLOCKER_TOOL {
            let reason = args["reason"]
                .as_str()
                .unwrap_or("no reason given")
                .to_string();
            let needs = args["needs"].as_str().map(str::to_string);
            if !run.state.notes.blockers.contains(&reason) {
                run.state.notes.blockers.push(reason.clone());
            }
            self.store
                .append_message(
                    run.id,
                    &Message::tool_result(
                        call_id,
                        "Blocker reported. Your manager has been notified.",
                        false,
                    ),
                )
                .await?;
            self.set_status(run, AgentStatus::Blocked, Some(reason.clone()))
                .await?;
            self.publish(
                EventKind::AgentBlocked,
                format!("{} is blocked: {reason}", run.state.identity.name),
                run,
                json!({"reason": reason, "needs": needs}),
            );
            self.publish(
                EventKind::AgentRequestedHelp,
                format!("{} requested assistance", run.state.identity.name),
                run,
                json!({"reason": reason, "needs": needs}),
            );
            return Ok(Settled::Stop);
        }

        let effect = self.tools.effect(name);
        let record = ToolExecution {
            run_id: run.id,
            call_id: call_id.to_string(),
            tool: name.to_string(),
            arguments: args.clone(),
            effect,
            status: ExecutionStatus::Started,
            result: None,
            started_at: aai_core::now(),
            finished_at: None,
        };
        let output = match self.store.begin_execution(&record).await? {
            // First time this call is seen: run it.
            None => match self.execute(run, call_id, name, args).await? {
                Some(out) => out,
                None => return Ok(Settled::Stop),
            },
            Some(prev) => match (prev.status, prev.result) {
                // Held for approval: decided by now, or the run waits again. Never re-run.
                (ExecutionStatus::AwaitingApproval, held) => {
                    match self.decided_output(run, call_id, name, held).await? {
                        Some(out) => out,
                        None => return Ok(Settled::Stop),
                    }
                }
                // Already finished, decided or cancelled before: reuse the recorded result.
                (
                    ExecutionStatus::Succeeded
                    | ExecutionStatus::Failed
                    | ExecutionStatus::Cancelled,
                    Some(out),
                ) => out,
                // Read-only calls are safe to repeat.
                _ if prev.effect == ToolEffect::Read => {
                    match self.execute(run, call_id, name, args).await? {
                        Some(out) => out,
                        None => return Ok(Settled::Stop),
                    }
                }
                // Started but never confirmed, with side effects: do not repeat.
                _ => {
                    let out = ToolOutput::error(format!(
                        "OUTCOME UNKNOWN: `{name}` was started before an interruption and never confirmed. \
                         It may or may not have taken effect. It was NOT run again. \
                         Inspect the current state to find out what happened before deciding whether to retry."
                    ));
                    self.store
                        .finish_execution(run.id, call_id, ExecutionStatus::Uncertain, Some(&out))
                        .await?;
                    out
                }
            },
        };
        self.store
            .append_message(
                run.id,
                &Message::tool_result(call_id, output.content.clone(), output.is_error),
            )
            .await?;
        if run
            .state
            .awaiting_approval
            .as_ref()
            .is_some_and(|a| a.call_id == call_id)
        {
            run.state.awaiting_approval = None;
        }
        run.state.notes.add_files(&output.files_modified);
        if !output.is_error {
            run.state.last_completed_action = Some(format!("{name}({})", short(&args.to_string())));
        }
        self.store.save(run).await?;
        Ok(if output.cancelled {
            Settled::Cancelled
        } else {
            Settled::Continue
        })
    }

    /// Run the call. `None`: it was held for approval and the run now waits.
    async fn execute(
        &self,
        run: &mut Run,
        call_id: &str,
        name: &str,
        args: &serde_json::Value,
    ) -> Result<Option<ToolOutput>, RuntimeError> {
        let out = self.tools.execute(run, name, args).await;
        if let Some(approval_id) = out.held_for_approval.clone() {
            self.store.hold_execution(run.id, call_id, &out).await?;
            self.await_approval(run, call_id, name, approval_id).await?;
            return Ok(None);
        }
        self.store
            .finish_execution(run.id, call_id, exec_status(&out), Some(&out))
            .await?;
        Ok(Some(out))
    }
}

const ACTIVE: &[AgentStatus] = &[
    AgentStatus::Planning,
    AgentStatus::Researching,
    AgentStatus::Working,
    AgentStatus::Coding,
    AgentStatus::Testing,
    AgentStatus::Reviewing,
    AgentStatus::SwitchingModel,
    // A crash after recovery but before the next step leaves a run here.
    AgentStatus::Recovering,
];

fn report(run: Run, act: Activation) -> RunReport {
    RunReport {
        run,
        switches: act.switches,
        handovers: act.handovers,
    }
}

/// Tool calls in the latest assistant message that have no result yet.
fn pending_calls(transcript: &[Message]) -> Vec<(String, String, serde_json::Value)> {
    let Some(idx) = transcript.iter().rposition(|m| m.role == Role::Assistant) else {
        return vec![];
    };
    let answered: HashSet<&str> = transcript[idx + 1..]
        .iter()
        .flat_map(|m| &m.content)
        .filter_map(|p| {
            if let ContentPart::ToolResult { call_id, .. } = p {
                Some(call_id.as_str())
            } else {
                None
            }
        })
        .collect();
    transcript[idx]
        .content
        .iter()
        .filter_map(|p| match p {
            ContentPart::ToolCall {
                id,
                name,
                arguments,
            } if !answered.contains(id.as_str()) => {
                Some((id.clone(), name.clone(), arguments.clone()))
            }
            _ => None,
        })
        .collect()
}

/// Merge a `record_progress` call into the run's notes. Returns the activity
/// status the agent declared, if any.
fn apply_progress(run: &mut Run, args: &serde_json::Value) -> Option<AgentStatus> {
    let strings = |key: &str| -> Vec<String> {
        args[key]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|v| v.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default()
    };
    let n = &mut run.state.notes;
    for (key, list) in [
        ("completed", &mut n.completed),
        ("decisions", &mut n.decisions),
        ("findings", &mut n.findings),
    ] {
        for item in strings(key) {
            if !list.contains(&item) {
                list.push(item);
            }
        }
    }
    if args.get("pending").is_some_and(serde_json::Value::is_array) {
        n.pending = strings("pending");
    }
    if let Some(a) = args["next_action"].as_str() {
        n.next_action = Some(a.to_string());
    }
    if let Some(last) = n.completed.last() {
        run.state.last_completed_action = Some(last.clone());
    }
    args["activity"]
        .as_str()
        .and_then(AgentStatus::from_activity)
}

fn status_label(s: AgentStatus) -> String {
    serde_json::to_value(s)
        .ok()
        .and_then(|v| v.as_str().map(|x| x.replace('_', " ")))
        .unwrap_or_default()
}

fn short(s: &str) -> String {
    if s.chars().count() > 100 {
        format!("{}…", s.chars().take(100).collect::<String>())
    } else {
        s.to_string()
    }
}
