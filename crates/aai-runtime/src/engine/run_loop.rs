//! The step loop that drives one activation of a run.

use super::*;
use aai_gateway::StopReason;

/// The result given to a tool call from a reply that hit its output limit.
pub(crate) const CUT_OFF_CALL: &str = "Not run: your reply reached its output limit (max_tokens) before this call was complete, \
     so its arguments may be cut off. Make the call again; if it carries a lot of content, split it into smaller calls.";

/// How many empty answers in a row a run asks again after.
const EMPTY_ANSWERS_ASKED_AGAIN: u32 = 2;
const EMPTY_ANSWER_NOTE: &str = "Your last reply was empty. If the work is done, say what you did and what the result is. \
     If it is not, go on with the next step.";
/// Why a run fails when the model keeps answering nothing.
pub const EMPTY_ANSWER: &str = "the AI answered with nothing, also when asked again";

/// Why a run pauses when its running tool call was cancelled and the control
/// names no reason of its own.
pub const CALL_CANCELLED: &str = "a running tool call was cancelled";

/// Why a run pauses when its model request was dropped and the control names
/// no reason of its own.
pub const REQUEST_CUT_OFF: &str = "a running model request was stopped";

impl Engine {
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
                            .unwrap_or_else(|| CALL_CANCELLED.to_string());
                        self.pause(&mut run, reason, &mut act).await?;
                        break;
                    }
                }
            }

            // Every call of the step has its result: the loop breaker's note,
            // if one is due, can go in now (then the transcript is read again).
            if run.state.loop_guard.note_due.is_some() {
                self.flush_loop_note(&mut run).await?;
                continue;
            }

            // The step boundary: notes the owner sent are read now, between
            // model calls and never during a tool call.
            if !self.deliver_notes(&run).await?.is_empty() {
                continue;
            }

            // Also here: "Compact now", asked for while the run was working.
            self.settle_compaction_request(&mut run, &transcript)
                .await?;

            if run.state.steps >= self.cfg.max_steps {
                let reason = format!(
                    "step limit of {} reached without completing",
                    self.cfg.max_steps
                );
                self.fail(&mut run, &reason, StopCause::StepLimit).await?;
                break;
            }

            // Make sure a model is serving the run.
            let tools = self.tool_specs(&run);
            // What the model sees; the stored transcript stays as it is.
            let view = self.shaper.transcript(&run, &transcript);
            let estimate = self
                .shaper
                .request(
                    &run,
                    &transcript,
                    build_request(&run, &view, tools.clone(), None, self.cfg.budget).0,
                )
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
                build_request(&run, &view, tools, handover.as_ref(), self.cfg.budget);
            let req = self.shaper.request(&run, &transcript, req);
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
                // The step this request is for; recorded with its usage so
                // the run's per-step trace reads the gateway's own rows.
                run_id: Some(run.id),
                run_step: Some(run.state.steps.saturating_add(1)),
                // An employee's own work: nobody clicked.
                by_owner: None,
            };

            // Dropping the request closes its connection. Nothing of it is in
            // the transcript, so the same step is asked again on resume.
            let cut_off = self.control.cut_off(&run);
            let answer = tokio::select! {
                biased;
                () = async {
                    match &cut_off {
                        Some(token) => token.cancelled().await,
                        None => std::future::pending().await,
                    }
                } => None,
                answer = self.models.call(&model, &req, &ctx) => Some(answer),
            };
            let Some(answer) = answer else {
                let reason = self
                    .control
                    .should_pause(&run)
                    .unwrap_or_else(|| REQUEST_CUT_OFF.to_string());
                self.pause(&mut run, reason, &mut act).await?;
                break;
            };
            match answer {
                Ok(resp) => {
                    let empty = resp.tool_calls().next().is_none() && resp.text().trim().is_empty();
                    // Some providers refuse a transcript with an empty reply in it.
                    if !empty {
                        self.store.append_message(run.id, &resp.message).await?;
                        run.state.empty_answers = 0;
                    }
                    run.state.steps += 1;
                    run.state.pending_handover = false;
                    run.state.input_tokens += u64::from(resp.usage.input_tokens.unwrap_or(0));
                    run.state.output_tokens += u64::from(resp.usage.output_tokens.unwrap_or(0));
                    if resp.stop_reason == StopReason::MaxTokens {
                        // Shown in the run's details: this answer is not whole.
                        run.state.cut_offs.push(crate::state::CutOff {
                            step: run.state.steps,
                            output_tokens: resp.usage.output_tokens,
                        });
                    }
                    if resp.stop_reason == StopReason::MaxTokens
                        && resp.tool_calls().next().is_some()
                    {
                        // The reply was cut off: its tool calls' arguments may
                        // be incomplete (half a file, half a command). None of
                        // them runs; the model is told to make them again.
                        for (id, ..) in resp.tool_calls() {
                            let note = Message::tool_result(id, CUT_OFF_CALL, true);
                            self.store.append_message(run.id, &note).await?;
                        }
                        self.store.save(&mut run).await?;
                        continue;
                    }
                    if empty {
                        // Nothing was delivered, so the work is not done.
                        run.state.empty_answers += 1;
                        if run.state.empty_answers > EMPTY_ANSWERS_ASKED_AGAIN {
                            let cause = StopCause::RequestRejected {
                                code: "empty_answer".into(),
                            };
                            self.fail(&mut run, EMPTY_ANSWER, cause).await?;
                            break;
                        }
                        let note = Message::user(EMPTY_ANSWER_NOTE);
                        self.store.append_message(run.id, &note).await?;
                        self.store.save(&mut run).await?;
                        continue;
                    }
                    if resp.tool_calls().next().is_none() {
                        run.state.result = Some(resp.text());
                        run.state.last_completed_action = Some("Delivered the final result".into());
                        self.set_status(&mut run, AgentStatus::Completed, None)
                            .await?;
                        self.publish(
                            EventKind::AgentCompleted,
                            format!("{} completed: {}", run.state.identity.name, short(&run.objective)),
                            &run,
                            json!({"steps": run.state.steps, "model_switches": run.state.model_switches, "task_kind": run.state.needs.task_kind}),
                        );
                        break;
                    }
                    self.store.save(&mut run).await?;
                }
                // Nothing may serve this call right now (a budget cap, say): every
                // model would be refused alike, so wait instead of switching.
                Err(f) if f.kind == FailureKind::NoRoute => {
                    self.wait_for_resources(&mut run, &f, &act).await?;
                    break;
                }
                Err(f) if f.kind == FailureKind::Fatal => {
                    self.fail(
                        &mut run,
                        &format!("model request rejected: {}", f.message),
                        StopCause::RequestRejected { code: f.code },
                    )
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
                                f.code.as_str(),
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
        if run.status.is_terminal() {
            self.drop_compaction_request(run.id)?;
        }
        Ok(report(run, act))
    }
}

pub(super) fn report(run: Run, act: Activation) -> RunReport {
    RunReport {
        run,
        switches: act.switches,
        handovers: act.handovers,
    }
}

/// Tool calls in the latest assistant message that have no result yet.
pub(super) fn pending_calls(transcript: &[Message]) -> Vec<(String, String, serde_json::Value)> {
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
