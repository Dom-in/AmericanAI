//! Settling and executing the tool calls of one step.

use super::*;

impl Engine {
    /// Resolve one tool call and append its result to the transcript, and
    /// say whether the run carries on, has stopped (the agent reported a
    /// blocker, or the call is held for approval), or must pause because the
    /// call was cancelled while it ran.
    pub(super) async fn settle_call(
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
            self.stop(
                run,
                AgentStatus::Blocked,
                reason.clone(),
                StopCause::Blocker,
            )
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

        if self
            .shaper
            .runtime_tools(run)
            .iter()
            .any(|t| t.name == name)
        {
            // Read-only helpers answered from the run's own record.
            let transcript = self.store.messages(run.id).await?;
            let (text, is_error) = match self.shaper.answer(run, &transcript, name, args) {
                Some(text) => (text, false),
                None => (format!("{name} is not available for this run."), true),
            };
            self.store
                .append_message(run.id, &Message::tool_result(call_id, text, is_error))
                .await?;
            return Ok(Settled::Continue);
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
        if self.check_repeat(run, name, args, &output).await? {
            return Ok(Settled::Stop);
        }
        Ok(if output.cancelled {
            Settled::Cancelled
        } else {
            Settled::Continue
        })
    }

    /// Run the call. `None`: it was held for approval and the run now waits.
    pub(super) async fn execute(
        &self,
        run: &mut Run,
        call_id: &str,
        name: &str,
        args: &serde_json::Value,
    ) -> Result<Option<ToolOutput>, RuntimeError> {
        let mut out = self.tools.execute(run, name, args).await;
        if let Some(masked) = out.masked_arguments.take() {
            self.store.mask_call(run.id, call_id, &masked).await?;
        }
        if let Some(approval_id) = out.held_for_approval.clone() {
            self.store.hold_execution(run.id, call_id, &out).await?;
            self.await_approval(run, call_id, name, approval_id, &out.content)
                .await?;
            return Ok(None);
        }
        self.store
            .finish_execution(run.id, call_id, exec_status(&out), Some(&out))
            .await?;
        Ok(Some(out))
    }
}

/// Merge a `record_progress` call into the run's notes. Returns the activity
/// status the agent declared, if any.
pub(super) fn apply_progress(run: &mut Run, args: &serde_json::Value) -> Option<AgentStatus> {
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
