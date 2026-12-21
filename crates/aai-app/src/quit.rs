//! Ending the work before the application quits (v0.1.2), and which work is
//! really moving (for keeping the computer awake).
//!
//! [`AppCore::stop_all_work`] asks every executing run to stop: a tool call
//! under way is cancelled, the run pauses after its step in flight with its
//! checkpoint kept, and it can be started again later. Unlike the owner's
//! Stop on one run it waits for the answer a model is giving. It then waits until the workers have ended, so the
//! process does not go away in the middle of a step.

use crate::chat::CancelReason;
use crate::{ActiveWork, AppCore};
use aai_core::CoreResult;
use aai_core::id::RunId;
use serde::Serialize;
use std::collections::HashSet;
use std::time::Duration;

/// How often the workers are looked at while they wind down.
const POLL: Duration = Duration::from_millis(100);

/// Who is doing what right now, by name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct WorkingNow {
    /// `None` when the work has no employee, or the name could not be read.
    pub employee: Option<String>,
    pub task: String,
}

/// What [`AppCore::stop_all_work`] left running.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct StopAllReport {
    /// Work that has not reached the end of its step yet.
    pub still_working: Vec<ActiveWork>,
    /// Chat replies that have not ended yet.
    pub still_replying: usize,
}

impl StopAllReport {
    pub fn finished(&self) -> bool {
        self.still_working.is_empty() && self.still_replying == 0
    }
}

impl AppCore {
    /// Executing work that is really moving: not asked to stop, not held by
    /// an owner pause, and none at all under the emergency stop.
    pub fn work_advancing(&self) -> Vec<ActiveWork> {
        if self.is_stopped() {
            return Vec::new();
        }
        self.work_running()
            .into_iter()
            .filter(|w| !w.stop_requested)
            .filter(|w| w.employee_id.is_none_or(|e| self.pauses.held(e).is_none()))
            .collect()
    }

    /// The executing work with the names the owner knows.
    pub async fn working_now(&self) -> Vec<WorkingNow> {
        let mut out = Vec::new();
        for w in self.work_running() {
            let employee = match w.employee_id {
                None => None,
                Some(id) => match self.org.get_employee(id).await {
                    Ok(e) => Some(e.name),
                    Err(e) => {
                        tracing::warn!(employee = %id, error = %e, "could not read the name of a working employee");
                        None
                    }
                },
            };
            out.push(WorkingNow {
                employee,
                task: w.task_title,
            });
        }
        out
    }

    /// Stop every run and chat reply and wait up to `wait` for them to end.
    /// Work that starts meanwhile (an automation, a retry) is stopped too.
    /// Nothing is killed: what has not ended in time is reported.
    pub async fn stop_all_work(&self, wait: Duration) -> CoreResult<StopAllReport> {
        let deadline = tokio::time::Instant::now() + wait;
        let mut asked: HashSet<RunId> = HashSet::new();
        loop {
            let running = self.work_running();
            let replying = self.active_turns();
            if replying > 0 {
                self.turns.cancel_all(CancelReason::User);
            }
            if running.is_empty() && replying == 0 {
                return Ok(StopAllReport::default());
            }
            for w in &running {
                match self.dispatcher.open_run(w.task_id).await? {
                    Some(run) if w.stop_requested && asked.contains(&run.id) => {}
                    Some(run) => match self.stop_run_after_step(run.id).await {
                        Ok(()) => {
                            asked.insert(run.id);
                        }
                        // Ended on its own in between: nothing left to stop.
                        Err(e) => {
                            tracing::debug!(task = %w.task_id, error = %e, "work ended before it was asked to stop")
                        }
                    },
                    None => {
                        self.ask_work_to_stop(w.task_id, false).await;
                    }
                }
            }
            if tokio::time::Instant::now() >= deadline {
                return Ok(StopAllReport {
                    still_working: self.work_running(),
                    still_replying: self.active_turns(),
                });
            }
            tokio::time::sleep(POLL).await;
        }
    }
}
