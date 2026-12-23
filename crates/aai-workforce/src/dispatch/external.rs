//! The dispatcher's path for employees staffed on an external agent CLI
//! (see [`crate::external`]). The run record is updated here instead of by
//! the engine; the task's status follows it as for any run, except that a
//! finished external run always goes to review.

use super::{Dispatcher, WorkOutcome};
use crate::external::{ExternalOutcome, ExternalWork, Handover, HandoverTo, LaunchWait};
use aai_core::{CoreError, CoreResult};
use aai_runtime::{AgentStatus, Run, StopCause};
use aai_tasks::{FailureCategory, FailureInfo, Task, TaskResult, TaskStatus, Transition};

impl Dispatcher {
    /// The external agent `employee` is staffed on, when external work is
    /// connected and they are.
    pub(super) async fn external_agent(
        &self,
        employee: aai_core::id::EmployeeId,
    ) -> CoreResult<Option<String>> {
        match &self.external {
            Some(x) => x.staffed_on(employee).await,
            None => Ok(None),
        }
    }

    /// Whether a run waiting for approval may continue by itself: a person
    /// answered. Never true because no question was found.
    pub async fn approval_decided(&self, run: &Run) -> CoreResult<bool> {
        Ok(self.launch_wait(run).await? == LaunchWait::Answered)
    }

    /// Where the question stands that a run waiting for approval waits for:
    /// for an external run its launch, otherwise the tool call it holds.
    pub async fn launch_wait(&self, run: &Run) -> CoreResult<LaunchWait> {
        if run.status == AgentStatus::WaitingForApproval
            && run.state.awaiting_approval.is_none()
            && let (Some(x), Some(task)) = (&self.external, run.task_id)
            && x.staffed_on(run.employee_id).await?.is_some()
        {
            let task = self.tasks.get_task(task).await?;
            return x.launch_wait(&task).await;
        }
        Ok(match self.engine.approval_decided(run).await? {
            true => LaunchWait::Answered,
            false => LaunchWait::Unanswered,
        })
    }

    pub(super) async fn work_external(
        &self,
        task: Task,
        mut run: Run,
        agent: &str,
        resumed: bool,
    ) -> CoreResult<WorkOutcome> {
        let Some(x) = self.external.clone() else {
            return Err(CoreError::Internal("external work is not connected".into()));
        };
        // A model carrying the task on holds a tool call for a person: it
        // goes on with it, never cut off for the agent coming back.
        if run.state.awaiting_approval.is_some()
            && let Some(h) = x.holding_backup(&run).await?
        {
            return self.carry_on_model(task, run, agent, h, false).await;
        }
        // A stand-in's turn that never ended (the app closed, a panic): the
        // run is the employee's own again.
        if let Some(s) = run.state.stand_in.take() {
            tracing::warn!(run = %run.id, "a backup model's turn had not ended; the run's own model needs are back");
            run.state.needs = s.own_needs;
            self.engine.store().save(&mut run).await?;
        }
        // Still waiting for the owner to approve the launch: nothing to do.
        if run.status == AgentStatus::WaitingForApproval
            && x.launch_wait(&task).await? == LaunchWait::Unanswered
        {
            let task = if task.status == TaskStatus::Waiting {
                task
            } else {
                self.settle_external(task.id, &run, agent).await?
            };
            return Ok(WorkOutcome {
                task,
                run,
                model_switches: 0,
                resumed: true,
            });
        }

        let before = task.status;
        if before != TaskStatus::InProgress {
            self.tasks
                .transition(task.id, Transition::to(TaskStatus::InProgress))
                .await?;
        }
        run.status = AgentStatus::Working;
        run.state.status_reason = None;
        run.state.stop_cause = None;
        run.state.retry_at = None;
        if let Err(e) = self.engine.store().save(&mut run).await {
            let e = CoreError::from(e);
            self.revert(task.id, before, &e).await;
            return Err(e);
        }

        // A CLI takes no input mid-run: owner notes waiting for the task go
        // into its prompt now, and count as read only if it actually ran.
        let notes = self.engine.store().queued_notes(&run).await?;
        let mut briefed = run.clone();
        for n in &notes {
            briefed.objective.push_str("\n\n");
            briefed
                .objective
                .push_str(&aai_runtime::note_message_text(n));
        }
        let mut worked_by = agent.to_string();
        let first = x.work(&task, &briefed, agent).await;
        let outcome = match first {
            Ok(ExternalOutcome::AtLimit { reason, retry_at }) => {
                match self
                    .hand_over(x.as_ref(), &task, &briefed, agent, reason, retry_at)
                    .await
                {
                    Ok(Carried::Outcome(o, by)) => {
                        worked_by = by;
                        Ok(o)
                    }
                    Ok(Carried::Model(h)) => {
                        return self.carry_on_model(task, run, agent, h, true).await;
                    }
                    Err(e) => Err(e),
                }
            }
            other => other,
        };
        let outcome = match outcome {
            Ok(o) => o,
            Err(e) => {
                // The launch itself broke: this run is over, the task goes back.
                run.status = AgentStatus::Failed;
                run.state.status_reason = Some(format!("{agent} could not be run: {e}"));
                if let Err(save) = self.engine.store().save(&mut run).await {
                    tracing::error!(run = %run.id, error = %save, "could not record a failed external run");
                }
                self.revert(task.id, before, &e).await;
                return Err(e);
            }
        };
        if matches!(outcome, ExternalOutcome::Finished { .. }) && !notes.is_empty() {
            self.engine.deliver_these_notes(&run, notes).await?;
        }
        apply(&mut run, outcome);
        self.engine.store().save(&mut run).await?;
        let task = self.settle_external(task.id, &run, &worked_by).await?;
        Ok(WorkOutcome {
            task,
            run,
            model_switches: 0,
            resumed,
        })
    }

    /// `agent` is at its limit: the owner's backups in turn, each told why,
    /// until one ran or none is left. A backup at its own limit is skipped.
    async fn hand_over(
        &self,
        x: &dyn ExternalWork,
        task: &Task,
        briefed: &Run,
        agent: &str,
        reason: String,
        retry_at: Option<chrono::DateTime<chrono::Utc>>,
    ) -> CoreResult<Carried> {
        // The task waits, and says why: the limit, and the last backup that
        // was to carry on but did not.
        let wait = |ended: &Option<String>| {
            let reason = match ended {
                Some(said) => format!("{reason}; {said}"),
                None => reason.clone(),
            };
            Carried::Outcome(
                ExternalOutcome::Later { reason, retry_at },
                agent.to_string(),
            )
        };
        let mut tried: Vec<String> = Vec::new();
        let mut ended = None;
        for _ in 0..MAX_HANDOVERS {
            let Some(h) = x.backup(task, briefed, agent, retry_at, &tried).await? else {
                return Ok(wait(&ended));
            };
            let backup = match &h.to {
                HandoverTo::Model { .. } => return Ok(Carried::Model(h)),
                HandoverTo::App(backup) => backup.clone(),
            };
            if tried.contains(&backup) {
                return Ok(wait(&ended));
            }
            tried.push(backup.clone());
            let mut told = briefed.clone();
            told.objective.push_str("\n\n");
            told.objective.push_str(&h.note);
            match x.work(task, &told, &backup).await {
                // Its own limit is known now: its record ends, and the next
                // one is asked.
                Ok(ExternalOutcome::AtLimit { reason: why, .. }) => {
                    ended = x.backup_ended(task, briefed, &why).await.or(ended);
                }
                Ok(o) => return Ok(Carried::Outcome(o, backup)),
                Err(e) => {
                    let why = format!("{backup} could not be run: {e}");
                    x.backup_ended(task, briefed, &why).await;
                    return Err(e);
                }
            }
        }
        Ok(wait(&ended))
    }

    /// A model the engine runs carries the task on for `agent`: in the same
    /// folder, held to that one model, under every gate an engine run has
    /// (budgets, pauses, the emergency stop, tool approvals). `fresh`: it
    /// starts now and is told why.
    async fn carry_on_model(
        &self,
        task: Task,
        mut run: Run,
        agent: &str,
        h: Handover,
        fresh: bool,
    ) -> CoreResult<WorkOutcome> {
        let HandoverTo::Model { policy, folder } = h.to else {
            return Err(CoreError::Internal("not a model".into()));
        };
        // Kept on the run itself, so a turn that never ends properly is put
        // right at the next activation (see `work_external`).
        let kept = match run.state.stand_in.take() {
            Some(s) => s.own_needs,
            None => run.state.needs.clone(),
        };
        run.state.stand_in = Some(aai_runtime::StandIn {
            workspace: folder,
            own_needs: kept.clone(),
        });
        run.state.needs.policy = policy;
        run.state.needs.tools = true;
        if fresh {
            run.state.current_model = None;
            // Not "working": the engine would take it for an interrupted run.
            run.status = AgentStatus::WaitingForResources;
            run.state.status_reason = Some(h.reason.clone());
            run.state.retry_at = None;
        }
        self.engine.store().save(&mut run).await?;
        if fresh {
            self.engine
                .store()
                .append_message(run.id, &aai_gateway::Message::user(h.note.clone()))
                .await?;
        }
        // The status before this activation, to go back to; the agent app's
        // launch may have moved it on already.
        let before = task.status;
        if self.tasks.get_task(task.id).await?.status != TaskStatus::InProgress {
            self.tasks
                .transition(task.id, Transition::to(TaskStatus::InProgress))
                .await?;
        }
        if let Some(p) = &self.preparer
            && let Err(e) = p.prepare(&run).await
        {
            self.put_back(run.id, &kept).await;
            if let Some(x) = &self.external {
                x.backup_ended(&task, &run, &format!("it could not be started: {e}"))
                    .await;
            }
            self.revert(task.id, before, &e).await;
            return Err(e);
        }
        let ran = self.engine.run(run.id).await;
        if let Some(p) = &self.preparer {
            match &ran {
                Ok(r) => p.finished(&r.run).await,
                Err(_) => p.finished(&run).await,
            }
        }
        let mut run = match ran {
            Ok(r) => r.run,
            Err(e) => {
                let e = CoreError::from(e);
                self.put_back(run.id, &kept).await;
                // A conflict: another activation drives the run right now.
                if e.code() != "conflict" {
                    if let Some(x) = &self.external {
                        x.backup_ended(&task, &run, &format!("it stopped: {e}"))
                            .await;
                    }
                    self.revert(task.id, before, &e).await;
                }
                return Err(e);
            }
        };
        // The employee's own needs again: the next run may be the agent's.
        // Not while the model holds a tool call for a person: it goes on
        // with it, still confined to the task's folder.
        if !holds_a_call(&run) {
            run.state.needs = kept;
            run.state.stand_in = None;
        }
        if run.status == AgentStatus::Completed
            && let Some(x) = &self.external
            && let Some(said) = x.backup_finished(&task, &run, agent).await
        {
            let result = run.state.result.get_or_insert_with(String::new);
            result.push_str("\n\n");
            result.push_str(&said);
        }
        self.engine.store().save(&mut run).await?;
        let task = self.settle_external(task.id, &run, agent).await?;
        Ok(WorkOutcome {
            task,
            run,
            model_switches: 0,
            resumed: !fresh,
        })
    }

    /// Best effort: the run's own model needs back after a failed start.
    /// Should this fail too, the next activation puts them back.
    async fn put_back(&self, id: aai_core::id::RunId, kept: &aai_runtime::ModelNeeds) {
        let put = async {
            let mut run = self.engine.store().get(id).await?;
            if holds_a_call(&run) {
                return Ok(());
            }
            run.state.needs = kept.clone();
            run.state.stand_in = None;
            self.engine.store().save(&mut run).await
        };
        if let Err(e) = put.await {
            tracing::error!(run = %id, error = %e, "could not give a run its own model needs back");
        }
    }

    async fn settle_external(
        &self,
        task_id: aai_core::id::TaskId,
        run: &Run,
        agent: &str,
    ) -> CoreResult<Task> {
        let reason = run.state.status_reason.clone().unwrap_or_default();
        match run.status {
            AgentStatus::Completed => {
                let task = self.tasks.get_task(task_id).await?;
                let result = TaskResult {
                    summary: run.state.result.clone().unwrap_or_default(),
                    ..task.result.clone().unwrap_or_default()
                };
                self.tasks.record_result(task_id, result).await?;
                // An external agent's report is untrusted and its changes are
                // unmerged: a person or a reviewer checks them.
                let t = Transition::to(TaskStatus::Reviewing)
                    .with_reason(format!("{agent} finished; its changes await review"));
                Ok(self.tasks.transition(task_id, t).await?.task)
            }
            AgentStatus::Failed => {
                let info = FailureInfo {
                    category: FailureCategory::Tool,
                    message: reason,
                };
                Ok(self.tasks.fail(task_id, info).await?.task)
            }
            AgentStatus::Blocked => self.hold(task_id, TaskStatus::Blocked, reason).await,
            AgentStatus::WaitingForApproval | AgentStatus::WaitingForResources => {
                self.hold(task_id, TaskStatus::Waiting, reason).await
            }
            AgentStatus::Paused => {
                self.hold(task_id, TaskStatus::Waiting, format!("Paused: {reason}"))
                    .await
            }
            other => Err(CoreError::Internal(format!(
                "external run ended in unexpected status {other:?}"
            ))),
        }
    }
}

/// The run waits for a person's answer to a tool call it holds.
fn holds_a_call(run: &Run) -> bool {
    run.status == AgentStatus::WaitingForApproval && run.state.awaiting_approval.is_some()
}

/// At most this many backups are tried for one limit.
const MAX_HANDOVERS: usize = 8;

/// What carrying on after a limit came to.
enum Carried {
    /// How the launch ended, and by whom.
    Outcome(ExternalOutcome, String),
    /// A model the engine runs carries on.
    Model(Handover),
}

/// Record how the launch ended on the run.
fn apply(run: &mut Run, outcome: ExternalOutcome) {
    match outcome {
        ExternalOutcome::Finished {
            summary,
            success: true,
            notice,
        } => {
            run.status = AgentStatus::Completed;
            run.state.result = Some(summary);
            if let Some(n) = notice {
                run.state.stop_cause = Some(n.cause);
                run.state.status_reason = Some(n.detail).filter(|d| !d.is_empty());
            }
        }
        ExternalOutcome::Finished {
            summary,
            success: false,
            ..
        } => {
            run.status = AgentStatus::Failed;
            run.state.status_reason = Some(summary);
        }
        ExternalOutcome::NeedsApproval { reason } => {
            run.status = AgentStatus::WaitingForApproval;
            run.state.awaiting_approval = None;
            run.state.status_reason = Some(reason);
        }
        ExternalOutcome::Later { reason, retry_at }
        | ExternalOutcome::AtLimit { reason, retry_at } => {
            run.status = AgentStatus::WaitingForResources;
            run.state.status_reason = Some(reason);
            run.state.retry_at = retry_at;
        }
        ExternalOutcome::Denied { reason } => {
            run.status = AgentStatus::Blocked;
            run.state.status_reason = Some(reason);
            run.state.stop_cause = Some(StopCause::LaunchRefused);
        }
        ExternalOutcome::OverBudget {
            reason,
            retry_at,
            unchecked,
        } => {
            // Recorded as the budget gate records a stopped model call, so
            // every screen says it the same way.
            let code = if unchecked {
                crate::BUDGET_CHECK_FAILED
            } else {
                crate::BUDGET_BLOCKED
            };
            run.status = AgentStatus::WaitingForResources;
            run.state.status_reason = Some(reason);
            run.state.retry_at = retry_at;
            run.state.stop_cause = Some(StopCause::Model { code: code.into() });
        }
        ExternalOutcome::NoRunLimit { reason } => {
            run.status = AgentStatus::Blocked;
            run.state.status_reason = Some(reason);
            run.state.stop_cause = Some(StopCause::NoRunLimit);
        }
        ExternalOutcome::Stopped { reason } => {
            run.status = AgentStatus::Paused;
            run.state.status_reason = Some(reason);
        }
        ExternalOutcome::NoWorkPlace { reason, cause }
        | ExternalOutcome::Held { reason, cause } => {
            run.status = AgentStatus::Blocked;
            run.state.status_reason = Some(reason);
            run.state.stop_cause = Some(cause);
        }
    }
}
