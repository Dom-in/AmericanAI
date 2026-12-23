//! Status changes: pause, handover, model switch, waiting and failure.

use super::*;

impl Engine {
    /// Pause the run: handover report first, then the status and the event.
    pub(super) async fn pause(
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

    pub(super) async fn write_handover(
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
    pub(super) async fn switch_model(
        &self,
        run: &mut Run,
        reason: HandoverReason,
        cause: &ModelFailure,
        estimate: u32,
        act: &mut Activation,
    ) -> Result<bool, RuntimeError> {
        // Persist the handover first: if anything below fails, the work is still safe.
        let h = self.write_handover(run, reason, act).await?;
        act.last_failure = Some(cause.code.clone());
        let from = run.state.current_model.take();
        if let Some(m) = &from {
            act.exclude.push(m.clone());
            act.lost = Some((m.clone(), cause.clone()));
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

    pub(super) async fn wait_for_resources(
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
        // "No model left" says less than why the last one was lost.
        let code = match &act.last_failure {
            Some(lost) if f.code == "no_route" => lost.clone(),
            _ => f.code.clone(),
        };
        // The same: the model that failed and why, when nothing can take over.
        let lost = match &act.lost {
            Some((model, cause)) if f.code == "no_route" => {
                super::lost::lost_model_reason(model, cause)
            }
            _ => None,
        };
        self.stop(
            run,
            AgentStatus::WaitingForResources,
            lost.unwrap_or_else(|| f.message.clone()),
            StopCause::Model { code },
        )
        .await
    }

    pub(super) async fn fail(
        &self,
        run: &mut Run,
        reason: &str,
        cause: StopCause,
    ) -> Result<(), RuntimeError> {
        self.stop(run, AgentStatus::Failed, reason.to_string(), cause)
            .await?;
        self.publish(
            EventKind::AgentFailed,
            format!("{} failed: {reason}", run.state.identity.name),
            run,
            json!({"reason": reason}),
        );
        Ok(())
    }

    /// Move to a status the run stops in, recording what stopped it.
    pub(super) async fn stop(
        &self,
        run: &mut Run,
        status: AgentStatus,
        reason: String,
        cause: StopCause,
    ) -> Result<(), RuntimeError> {
        self.change_status(run, status, Some(reason), Some(cause))
            .await
    }

    /// Move to a status that needs no recorded cause; an earlier one is cleared.
    pub(super) async fn set_status(
        &self,
        run: &mut Run,
        status: AgentStatus,
        reason: Option<String>,
    ) -> Result<(), RuntimeError> {
        self.change_status(run, status, reason, None).await
    }

    async fn change_status(
        &self,
        run: &mut Run,
        status: AgentStatus,
        reason: Option<String>,
        cause: Option<StopCause>,
    ) -> Result<(), RuntimeError> {
        let changed = run.status != status;
        run.status = status;
        run.state.status_reason = reason;
        run.state.stop_cause = cause;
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
                // The name lets the activity line be written in the owner's language.
                json!({"status": status, "reason": run.state.status_reason, "name": run.state.identity.name}),
            );
        }
        Ok(())
    }

    pub(super) fn publish(
        &self,
        kind: EventKind,
        summary: String,
        run: &Run,
        mut extra: serde_json::Value,
    ) {
        if let Some(o) = extra.as_object_mut() {
            o.insert("run_id".into(), json!(run.id));
            o.insert("employee_id".into(), json!(run.employee_id));
            o.insert("company_id".into(), json!(run.company_id));
            o.insert("task_id".into(), json!(run.task_id));
            o.insert("model".into(), json!(run.state.current_model));
        }
        self.bus.publish(Event::new(kind, summary, extra));
    }
}

pub(super) fn status_label(s: AgentStatus) -> String {
    serde_json::to_value(s)
        .ok()
        .and_then(|v| v.as_str().map(|x| x.replace('_', " ")))
        .unwrap_or_default()
}
