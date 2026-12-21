//! Review-capacity throttle: a company can hold new task starts while its
//! owner's review inbox is full (`CompanyPolicy::review_backlog_limit`, off
//! by default).
//!
//! The check sits in [`AppCore::start_task_work`] next to the pause and
//! overlap checks, so every path that starts work (the board, the boss,
//! wake timers, automations, retries) is covered. Only a task without an
//! unfinished run is held: work already under way, including a run waiting
//! for an approval, is never stopped or held by it. A held task is left as it
//! is, refused with the reason (`Err(Conflict)`), listed by
//! [`AppCore::work_review_waits`] for the board, and announced once in
//! Activity (`TaskUpdated`, change `held_by_review_backlog`).
//!
//! A follower started with the application watches for review decisions and
//! policy changes and starts held tasks again once the count is below the
//! limit (or the limit is turned off). A task whose start is refused then,
//! for example because its employee is busy, stays held with that reason and
//! is tried again. The emergency stop ends all of this: tasks held when it is
//! pressed wait, also after it is released, until a person starts them with
//! [`AppCore::start_held_tasks`]. Coordination only: none of this
//! grants or removes a permission.

use crate::AppCore;
use crate::overlap::OverlapKind;
use aai_core::id::{CompanyId, TaskId};
use aai_core::{CoreError, CoreResult, Event, EventKind, Refusal, RefusalCode};
use aai_security::{Action, Actor, Resource};
use aai_tasks::{Task, TaskStatus};
use chrono::{DateTime, Utc};
use serde::Serialize;
use serde_json::json;
use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

/// How often held tasks are looked at again even without an event (a
/// decision whose event was missed, or a lagged subscriber).
const RECHECK_EVERY: Duration = Duration::from_secs(30);

/// What a held task waits for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum WaitCause {
    /// The review inbox is at the company's limit.
    ReviewQueue,
    /// The inbox has room, but the start was refused for another reason
    /// (`reason` says which). It is tried again by itself.
    StartRefused,
    /// Held when the emergency stop was pressed: a person must start it.
    OwnerStart,
}

/// What "Start held tasks" did.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct HeldStart {
    pub started: usize,
    pub still_held: usize,
}

/// The reason shown for [`WaitCause::OwnerStart`].
const OWNER_START_REASON: &str =
    "Held when the emergency stop was pressed. It starts when you press Start held tasks.";

/// A task whose start waits because the company's review inbox is full.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ReviewWait {
    pub task_id: TaskId,
    pub task_title: String,
    pub company_id: CompanyId,
    pub cause: WaitCause,
    /// The company's limit when the task was held.
    pub limit: u32,
    /// Items in the review inbox when the task was last checked.
    pub waiting_for_review: usize,
    /// For people: why it waits and when it starts.
    pub reason: String,
    pub since: DateTime<Utc>,
}

/// In-memory list of review waits of the work layer.
#[derive(Clone, Default)]
pub(crate) struct ReviewWaits {
    waits: Arc<Mutex<HashMap<TaskId, Entry>>>,
}

#[derive(Clone)]
struct Entry {
    wait: ReviewWait,
    /// The task's status when it was held. A task moved since then was dealt
    /// with by someone and is not started behind their back.
    status: TaskStatus,
}

impl ReviewWaits {
    fn lock(&self) -> MutexGuard<'_, HashMap<TaskId, Entry>> {
        // Plain data: a panicking holder leaves nothing half-updated that matters.
        self.waits.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Record a wait. True when it is new or its reason changed (worth
    /// announcing); the first `since` is kept. A task that waits for a person
    /// keeps waiting for one.
    fn note(&self, mut wait: ReviewWait, status: TaskStatus) -> bool {
        let mut all = self.lock();
        if let Some(old) = all.get(&wait.task_id) {
            if old.wait.cause == WaitCause::OwnerStart || old.wait.reason == wait.reason {
                return false;
            }
            wait.since = old.wait.since;
        }
        all.insert(wait.task_id, Entry { wait, status });
        true
    }

    /// The task started, or there is nothing left to hold.
    pub(crate) fn remove(&self, task: TaskId) {
        self.lock().remove(&task);
    }

    /// A start the queue had room for was refused: stay held with the reason.
    fn refused(&self, task: TaskId, why: &CoreError) {
        let why = why.to_string();
        if let Some(e) = self.lock().get_mut(&task)
            && e.wait.cause != WaitCause::OwnerStart
            // The queue filled up again: `note` has recorded that already.
            && !(e.wait.cause == WaitCause::ReviewQueue && why.contains(&e.wait.reason))
        {
            e.wait.cause = WaitCause::StartRefused;
            e.wait.reason = why;
        }
    }

    /// The emergency stop: nothing held starts again without a person.
    pub(crate) fn hold_for_owner(&self) {
        for e in self.lock().values_mut() {
            e.wait.cause = WaitCause::OwnerStart;
            e.wait.reason = OWNER_START_REASON.into();
        }
    }

    /// A person asked for the company's held tasks to start.
    fn allow_starts(&self, company: CompanyId) {
        for e in self.lock().values_mut() {
            if e.wait.company_id == company && e.wait.cause == WaitCause::OwnerStart {
                e.wait.cause = WaitCause::ReviewQueue;
            }
        }
    }

    /// The entry, when it may be started without a person.
    fn startable(&self, task: TaskId) -> Option<Entry> {
        self.lock()
            .get(&task)
            .filter(|e| e.wait.cause != WaitCause::OwnerStart)
            .cloned()
    }

    pub(crate) fn list(&self, company: CompanyId) -> Vec<ReviewWait> {
        let mut out: Vec<_> = self
            .lock()
            .values()
            .filter(|e| e.wait.company_id == company)
            .map(|e| e.wait.clone())
            .collect();
        out.sort_by_key(|w| (w.since, w.task_id));
        out
    }

    fn companies(&self) -> BTreeSet<CompanyId> {
        self.lock().values().map(|e| e.wait.company_id).collect()
    }
}

/// The reason shown on the board and returned to whoever tried to start.
pub fn wait_reason(limit: u32, waiting: usize) -> String {
    format!(
        "Waits: your review queue has {waiting} item(s) and this company holds new work at {limit}. It starts when the queue is below {limit}."
    )
}

pub(crate) fn review_queue_full(task: &Task, limit: u32, waiting: usize) -> Refusal {
    Refusal::new(
        RefusalCode::ReviewQueueFull,
        format!(
            "\"{}\" was not started: {}",
            task.title,
            wait_reason(limit, waiting)
        ),
    )
    .fact("waiting", waiting)
    .fact("limit", limit)
    .about("company", task.company)
}

/// Events after which the review inbox count or the limit may have changed,
/// or a worker ended. Not the release of the emergency stop: what it held
/// waits for a person.
fn may_release(event: &Event) -> bool {
    match event.kind {
        // Published by refused starts too; following them would try forever.
        EventKind::TaskUpdated => !matches!(
            event.payload["change"].as_str(),
            Some("overlap_held" | "overlap_warning" | "held_by_review_backlog")
        ),
        EventKind::TaskStatusChanged
        | EventKind::AgentResumed
        | EventKind::AgentStatusChanged
        | EventKind::AgentCompleted
        | EventKind::AgentFailed
        | EventKind::CompanyUpdated
        | EventKind::CompanyDeleted => true,
        _ => false,
    }
}

impl AppCore {
    /// Held tool calls plus handed-in work waiting for review in `company`:
    /// the same two sources the review inbox lists.
    pub async fn review_inbox_count(&self, company: CompanyId) -> CoreResult<usize> {
        let approvals = self
            .tools
            .approvals()
            .list_pending(Some(company))
            .await?
            .len();
        let mut filter =
            aai_tasks::TaskFilter::default().with_status(aai_tasks::TaskStatus::Reviewing);
        filter.company = Some(company);
        let reviews = self.tasks.list_tasks(&filter).await?.len();
        Ok(approvals + reviews)
    }

    /// The company's limit and what waits for review now, when that holds
    /// `task` back.
    pub(crate) async fn review_backlog(&self, task: &Task) -> CoreResult<Option<(u32, usize)>> {
        let limit = self
            .org
            .get_company(task.company)
            .await?
            .policy
            .review_backlog_limit;
        let Some(limit) = limit else {
            return Ok(None);
        };
        // Work already under way (an unfinished run) is never held here.
        if self.dispatcher.open_run(task.id).await?.is_some() {
            return Ok(None);
        }
        let waiting = self.review_inbox_count(task.company).await?;
        Ok((waiting >= limit as usize).then_some((limit, waiting)))
    }

    /// The start check: refused with the reason when the company's review
    /// inbox is at or over its limit and `task` would start new work.
    pub(crate) async fn hold_if_review_backlog(&self, task: &Task) -> CoreResult<()> {
        let Some((limit, waiting)) = self.review_backlog(task).await? else {
            return Ok(());
        };
        let reason = wait_reason(limit, waiting);
        let wait = ReviewWait {
            task_id: task.id,
            task_title: task.title.clone(),
            company_id: task.company,
            cause: WaitCause::ReviewQueue,
            limit,
            waiting_for_review: waiting,
            reason: reason.clone(),
            since: aai_core::now(),
        };
        if self.work.review.note(wait, task.status) {
            self.bus.publish(Event::new(
                EventKind::TaskUpdated,
                format!(
                    "Work on \"{}\" waits for the review queue: {reason}",
                    task.title
                ),
                json!({
                    "task_id": task.id, "company_id": task.company,
                    "change": "held_by_review_backlog",
                    "limit": limit, "waiting_for_review": waiting,
                }),
            ));
        }
        Err(review_queue_full(task, limit, waiting).into())
    }

    /// The company's held tasks, oldest first. Only for a signed-in person
    /// who may see the company's tasks.
    pub async fn work_review_waits(
        &self,
        actor: &Actor,
        company: CompanyId,
    ) -> CoreResult<Vec<ReviewWait>> {
        let resource = Resource::Task {
            company,
            task: None,
        };
        self.security
            .require(actor, Action::TaskView, &resource)
            .await?;
        Ok(self.work.review.list(company))
    }

    /// Start the company's held tasks now, also those the emergency stop
    /// left waiting for a person. Every start is still checked in full: what
    /// cannot start yet (the review inbox is at its limit, the employee is
    /// busy) stays held with the reason and starts by itself later.
    pub async fn start_held_tasks(
        &self,
        actor: &Actor,
        company: CompanyId,
    ) -> CoreResult<HeldStart> {
        let resource = Resource::Task {
            company,
            task: None,
        };
        self.security
            .require_and_record(
                actor,
                Action::TaskUpdate,
                &resource,
                json!({
                    "change": "start_held_tasks",
                    "tasks": self.work.review.list(company).len(),
                }),
            )
            .await?;
        self.ensure_running()?;
        self.work.review.allow_starts(company);
        let started = self.release_review_waits(company).await?.len();
        Ok(HeldStart {
            started,
            still_held: self.work.review.list(company).len(),
        })
    }

    /// Start again the held tasks of `company` when its review inbox is below
    /// the limit, or the limit is off. Tasks that wait for a person are left
    /// alone. Returns the tasks that started.
    pub(crate) async fn release_review_waits(&self, company: CompanyId) -> CoreResult<Vec<TaskId>> {
        let waits = self.work.review.list(company);
        if waits.is_empty() || self.is_stopped() {
            return Ok(Vec::new());
        }
        let limit = match self.org.get_company(company).await {
            Ok(c) => c.policy.review_backlog_limit,
            Err(aai_org::OrgError::CompanyNotFound(_)) => {
                for w in &waits {
                    self.work.review.remove(w.task_id);
                }
                return Ok(Vec::new());
            }
            Err(e) => return Err(e.into()),
        };
        let mut room = match limit {
            None => usize::MAX,
            Some(n) => (n as usize).saturating_sub(self.review_inbox_count(company).await?),
        };
        let mut started = Vec::new();
        // Oldest first; each start is checked again in full (pauses, overlap,
        // concurrency, the limit itself).
        for id in waits.into_iter().map(|w| w.task_id) {
            if room == 0 {
                break;
            }
            // Looked up again: the emergency stop may have come in between.
            let Some(entry) = self.work.review.startable(id) else {
                continue;
            };
            let moved = match self.tasks.get_task(id).await {
                Ok(t) => t.status != entry.status,
                Err(aai_tasks::TaskError::NotFound { .. }) => true,
                Err(e) => return Err(e.into()),
            };
            if moved || self.is_task_running(id) {
                self.work.review.remove(id);
                continue;
            }
            match self.start_task_work(id).await {
                Ok(_) => {
                    started.push(id);
                    room -= 1;
                }
                // A pause or an overlap starts what it holds again itself.
                Err(_) if self.held_elsewhere(company, id).await? => {
                    self.work.review.remove(id);
                }
                Err(e) => {
                    tracing::debug!(task = %id, error = %e, "a held task was not started yet");
                    self.work.review.refused(id, &e);
                }
            }
        }
        Ok(started)
    }

    /// Whether an owner pause or an overlap holds the task.
    pub(crate) async fn held_elsewhere(
        &self,
        company: CompanyId,
        task: TaskId,
    ) -> CoreResult<bool> {
        if self
            .work
            .held(Some(company))
            .iter()
            .any(|h| h.task_id == task)
        {
            return Ok(true);
        }
        let overlaps = self.overlap_notices().for_company(company).await?;
        Ok(overlaps
            .iter()
            .any(|n| n.task_id == task && n.kind == OverlapKind::Held))
    }

    /// Follow events for the life of the process and release held tasks
    /// when their company's review queue may have shrunk.
    pub(crate) fn spawn_review_throttle_follower(&self) {
        let core = self.clone();
        let mut rx = self.bus.subscribe();
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(RECHECK_EVERY);
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                let check = tokio::select! {
                    ev = rx.recv() => match ev {
                        Ok(ev) => may_release(&ev),
                        Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => true,
                        Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                    },
                    _ = tick.tick() => true,
                };
                if !check {
                    continue;
                }
                for company in core.work.review.companies() {
                    if let Err(e) = core.release_review_waits(company).await {
                        tracing::warn!(company = %company, error = %e, "could not look at tasks held for the review queue");
                    }
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wait(task: TaskId, company: CompanyId, reason: &str) -> ReviewWait {
        ReviewWait {
            task_id: task,
            task_title: "t".into(),
            company_id: company,
            cause: WaitCause::ReviewQueue,
            limit: 2,
            waiting_for_review: 2,
            reason: reason.into(),
            since: Utc::now(),
        }
    }

    #[test]
    fn a_wait_is_announced_once_per_reason_and_keeps_its_first_time() {
        let s = ReviewWaits::default();
        let (task, company) = (TaskId::new(), CompanyId::new());
        let first = wait(task, company, "a");
        let since = first.since;
        let assigned = TaskStatus::Assigned;
        assert!(s.note(first, assigned));
        assert!(!s.note(wait(task, company, "a"), assigned));
        assert!(s.note(wait(task, company, "b"), assigned));
        assert_eq!(s.list(company)[0].since, since);
        assert!(s.list(CompanyId::new()).is_empty());
        assert_eq!(s.companies().len(), 1);
        s.remove(task);
        assert!(s.list(company).is_empty());
    }

    #[test]
    fn after_the_emergency_stop_only_a_person_makes_it_startable() {
        let s = ReviewWaits::default();
        let (task, company) = (TaskId::new(), CompanyId::new());
        s.note(wait(task, company, "a"), TaskStatus::Assigned);
        assert!(s.startable(task).is_some());
        s.hold_for_owner();
        assert!(s.startable(task).is_none());
        // Neither another hold nor a refusal changes that.
        assert!(!s.note(wait(task, company, "b"), TaskStatus::Assigned));
        s.refused(task, &CoreError::Conflict("busy".into()));
        assert_eq!(s.list(company)[0].cause, WaitCause::OwnerStart);
        s.allow_starts(CompanyId::new());
        assert!(s.startable(task).is_none());
        s.allow_starts(company);
        assert!(s.startable(task).is_some());
    }

    #[test]
    fn refused_starts_do_not_trigger_the_next_try() {
        let event =
            |change: &str| Event::new(EventKind::TaskUpdated, "", json!({ "change": change }));
        assert!(may_release(&event("work_ended")));
        assert!(!may_release(&event("overlap_warning")));
        assert!(!may_release(&Event::new(
            EventKind::EmergencyResume,
            "",
            json!(null)
        )));
    }

    #[test]
    fn the_reason_names_the_queue_and_the_limit() {
        let r = wait_reason(3, 4);
        assert!(r.starts_with("Waits: your review queue"), "{r}");
        assert!(r.contains("4 item(s)") && r.contains("below 3"), "{r}");
    }
}
