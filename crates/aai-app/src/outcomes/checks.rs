//! The background pass over running jobs: due check-ins, passed deadlines,
//! finished jobs. It reads the records and tells the owner; it makes no
//! model call and starts no work.

use super::store::{CheckIn, CheckInKind, OutcomeJob, OutcomeStatus};
use crate::AppCore;
use aai_budget::format_micros;
use aai_comms::{EntityRefs, NewNotification, NotificationKind, Severity};
use aai_core::CoreResult;
use aai_tasks::TaskStatus;
use chrono::{DateTime, Utc};
use std::time::Duration;

/// What one [`AppCore::outcome_pass`] did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct OutcomePass {
    pub check_ins: usize,
    pub finished: usize,
}

const OPEN: [OutcomeStatus; 2] = [OutcomeStatus::Active, OutcomeStatus::Paused];

impl AppCore {
    /// The check-in tick (see `background`).
    pub(crate) fn spawn_outcome_checks(&self, every: Duration) {
        let core = self.clone();
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(every);
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                tick.tick().await;
                if let Err(e) = core.outcome_pass(aai_core::now()).await {
                    tracing::warn!(error = %e, "could not check the owned jobs");
                }
            }
        });
    }

    /// One pass at `now`. A job that cannot be checked is logged and the
    /// others still are.
    pub async fn outcome_pass(&self, now: DateTime<Utc>) -> CoreResult<OutcomePass> {
        let mut pass = OutcomePass::default();
        for job in self.outcome_store().open().await? {
            if let Err(e) = self.outcome_check(&job, now, &mut pass).await {
                tracing::warn!(job = %job.id, error = %e, "could not check a job");
            }
        }
        Ok(pass)
    }

    async fn outcome_check(
        &self,
        job: &OutcomeJob,
        now: DateTime<Utc>,
        pass: &mut OutcomePass,
    ) -> CoreResult<()> {
        let store = self.outcome_store();
        let status = match job.task_id {
            Some(t) => Some(self.tasks.get_task(t).await?.status),
            None => None,
        };
        match status {
            Some(TaskStatus::Completed) => {
                let ended = store
                    .set_status(&job.id, &OPEN, OutcomeStatus::Done, now)
                    .await?;
                if ended {
                    pass.finished += 1;
                    self.outcome_check_in(job, CheckInKind::Done, now).await?;
                }
                return Ok(());
            }
            // The task was cancelled or deleted outside the job.
            Some(TaskStatus::Cancelled) | None => {
                store
                    .set_status(&job.id, &OPEN, OutcomeStatus::Stopped, now)
                    .await?;
                return Ok(());
            }
            _ => {}
        }
        let kind = if job.deadline <= now && job.deadline_noted_at.is_none() {
            store.note_deadline(&job.id, now).await?;
            CheckInKind::Deadline
        } else if job.status == OutcomeStatus::Active
            && job.next_check_in_at.is_some_and(|at| at <= now)
        {
            CheckInKind::Routine
        } else {
            return Ok(());
        };
        store.schedule_next(job, now).await?;
        pass.check_ins += 1;
        self.outcome_check_in(job, kind, now).await
    }

    async fn outcome_check_in(
        &self,
        job: &OutcomeJob,
        kind: CheckInKind,
        now: DateTime<Utc>,
    ) -> CoreResult<()> {
        let view = self.outcome_view(job.clone()).await?;
        let f = view.figures;
        let entry = CheckIn {
            at: now,
            kind,
            figures: f,
        };
        self.outcome_store().add_check_in(&job.id, &entry).await?;
        let (notice, severity, title) = match kind {
            CheckInKind::Routine => (
                NotificationKind::SystemNotice,
                Severity::Info,
                format!("Check-in: \"{}\"", job.result),
            ),
            CheckInKind::Deadline => (
                NotificationKind::SystemNotice,
                Severity::Warning,
                format!("The deadline of \"{}\" has passed", job.result),
            ),
            CheckInKind::Done => (
                NotificationKind::TaskCompleted,
                Severity::Success,
                format!("\"{}\" is done", job.result),
            ),
        };
        let mut body = format!(
            "{}: {} of {} proofs met, {} spent of {}.",
            view.employee_name,
            f.met,
            f.total,
            format_micros(f.spent_micros),
            format_micros(job.cap_micros),
        );
        if f.unpriced_requests > 0 {
            body.push_str(&format!(
                " {} request(s) had no known price and are not in this figure.",
                f.unpriced_requests
            ));
        }
        if f.waiting_approvals > 0 {
            body.push_str(&format!(
                " {} approval(s) wait for you.",
                f.waiting_approvals
            ));
        }
        let note = NewNotification::new(notice, severity, title)
            .body(body)
            .entities(EntityRefs {
                task: job.task_id,
                employee: Some(job.employee_id),
                company: Some(job.company_id),
                ..Default::default()
            })
            .dedupe_key(format!("outcome:{}:{kind:?}:{now}", job.id));
        self.notifications.notify(note).await?;
        Ok(())
    }
}
