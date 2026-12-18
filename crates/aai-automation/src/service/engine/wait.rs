//! Waiting for events and resuming waiting runs.

use super::*;

impl AutomationService {
    pub(super) async fn run_wait_for_event(
        &self,
        wf: &Workflow,
        run: &mut WorkflowRun,
        step: &Step,
        existing: Option<StepRun>,
        now: DateTime<Utc>,
    ) -> AutomationResult<Flow> {
        let StepKind::WaitForEvent {
            kinds,
            topics,
            filter,
            timeout_secs,
            on_timeout,
        } = &step.kind
        else {
            return Err(AutomationError::Corrupt(format!(
                "step {} is not a wait_for_event step",
                step.id
            )));
        };
        if let Some(mut record) = existing {
            if record.status == StepStatus::WaitingEvent && record.wake_at.is_some_and(|w| w <= now)
            {
                record.error = Some(format!("no matching event arrived within {timeout_secs} s"));
                return match on_timeout {
                    Some(target) => {
                        self.advance(wf, run, record, StepStatus::TimedOut, Some(target))
                            .await
                    }
                    None => {
                        record.status = StepStatus::TimedOut;
                        record.finished_at = Some(now);
                        record.wake_at = None;
                        let message = format!("step '{}' timed out waiting for an event", step.id);
                        self.finish(wf, run, Some(&record), RunStatus::Failed, Some(message))
                            .await?;
                        Ok(Flow::Stop)
                    }
                };
            }
            return self
                .suspend(wf, run, &record, RunStatus::WaitingEvent)
                .await;
        }

        // First entry. The awaited event may already have happened (an agent
        // that finished before this step began): look at what the durable log
        // recorded since the previous step ended.
        let since = self
            .store()
            .steps_of(run.id)
            .await?
            .iter()
            .filter_map(|s| s.finished_at)
            .max()
            .or(run.started_at)
            .unwrap_or(run.created_at);
        let mut record = new_step(run, &step.id, now);
        record.attempts = 1;
        record.input = Some(
            json!({"kinds": kinds, "topics": topics, "filter": filter.source(), "timeout_secs": timeout_secs}),
        );
        if self.inner.config.event_lookback > 0 {
            let mut doc = self.context(wf, run).await?;
            let mut recent = self
                .inner
                .db
                .events()
                .recent(self.inner.config.event_lookback)
                .await?;
            recent.reverse();
            for event in recent.iter().filter(|e| e.at >= since) {
                let incoming = Incoming::from_event(event);
                if !incoming.matches(kinds, topics) {
                    continue;
                }
                doc["event"] = incoming.document();
                match filter.eval(&doc) {
                    Ok(true) => {
                        record.output = Some(incoming.document());
                        return self
                            .advance(wf, run, record, StepStatus::Succeeded, step.next.as_deref())
                            .await;
                    }
                    Ok(false) => {}
                    Err(e) => {
                        return self
                            .fail(
                                wf,
                                run,
                                record,
                                format!("event filter could not be evaluated: {e}"),
                            )
                            .await;
                    }
                }
            }
        }
        record.status = StepStatus::WaitingEvent;
        record.wake_at = Some(after_secs(now, *timeout_secs));
        self.suspend(wf, run, &record, RunStatus::WaitingEvent)
            .await
    }

    /// Hand an incoming event to every run waiting for one.
    pub(crate) async fn resume_waiters(
        &self,
        incoming: &Incoming,
        report: &mut EventDispatch,
    ) -> AutomationResult<()> {
        for waiting in self
            .store()
            .runs_with_status(RunStatus::WaitingEvent)
            .await?
        {
            let Some(_claim) = self.claim(waiting.id) else {
                continue;
            };
            match self.try_resume(waiting.id, incoming).await {
                Ok(true) => report.resumed.push(waiting.id),
                Ok(false) => {}
                Err(e) => {
                    tracing::error!(run = %waiting.id, error = %e, "automation: could not deliver event to waiting run");
                    report.errors.push(format!("run {}: {e}", waiting.id));
                }
            }
        }
        if !report.resumed.is_empty() {
            self.inner.wake.notify_one();
        }
        Ok(())
    }

    /// The caller holds the claim on the run.
    pub(super) async fn try_resume(
        &self,
        run_id: WorkflowRunId,
        incoming: &Incoming,
    ) -> AutomationResult<bool> {
        let Some(mut run) = self.store().get_run(run_id).await? else {
            return Ok(false);
        };
        if run.status != RunStatus::WaitingEvent {
            return Ok(false);
        }
        let wf = self.definition_of(&run).await?;
        let Some(step_id) = run.current_step.clone() else {
            return Ok(false);
        };
        let Some(step) = wf.spec.step(&step_id) else {
            return Ok(false);
        };
        let StepKind::WaitForEvent {
            kinds,
            topics,
            filter,
            ..
        } = &step.kind
        else {
            return Ok(false);
        };
        if !incoming.matches(kinds, topics) {
            return Ok(false);
        }
        let mut doc = self.context(&wf, &run).await?;
        doc["event"] = incoming.document();
        let holds = filter.eval(&doc).map_err(|e| {
            AutomationError::Corrupt(format!("event filter of step {step_id}: {e}"))
        })?;
        if !holds {
            return Ok(false);
        }
        let Some(mut record) = self.store().get_step(run_id, &step_id).await? else {
            return Ok(false);
        };
        record.status = StepStatus::Succeeded;
        record.output = Some(incoming.document());
        record.wake_at = None;
        record.finished_at = Some(self.now());
        run.status = RunStatus::Queued;
        run.current_step = step.next.clone();
        run.wake_at = None;
        self.store().save_run_and_step(&run, &record).await
    }
}
