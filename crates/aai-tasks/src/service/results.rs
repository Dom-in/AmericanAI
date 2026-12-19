//! Who may change a task's work record, and how a new result is merged into
//! the stored one.
//!
//! Rules, enforced here rather than trusted to callers (the model never
//! decides its own permissions):
//!
//! * the owner and the system may change any task;
//! * an employee may only change a task assigned to them or one they are the
//!   responsible manager of;
//! * evidence is the verification input, so a task's worker can never add or
//!   alter it: only its responsible manager (acting as reviewer, and only when
//!   not also the assignee), the owner or the system can;
//! * recording a result merges: evidence already stored is never dropped by a
//!   later recording, except that an author may revise their own verdict;
//! * status changes follow the same split ([`may_change_status`]): the
//!   assignee moves their own work along (start, submit for review or
//!   testing, block, report failure, hand it back), the responsible manager
//!   who is not also the assignee makes the manager decisions (accept or
//!   reject a review, cancel, triage, pause, reassign), and nobody else in
//!   the company may change the task's status at all. Claiming a Ready task
//!   from the pool is not a status change of this kind (see `claim`).

use super::TaskService;
use crate::actor::Actor;
use crate::error::TaskError;
use crate::model::{Evidence, Task, TaskResult};
use crate::status::TaskStatus;
use aai_core::id::EmployeeId;

/// The capacity in which the acting handle contributes to a task.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Contributor {
    /// The owner or the system: full authority.
    Authority,
    /// The responsible manager who is not also doing the work: may verify.
    Reviewer(EmployeeId),
    /// The assignee (or a manager who is also the assignee): may document
    /// the work, never verify it.
    Worker(EmployeeId),
}

impl TaskService {
    /// The capacity in which this handle's actor may change `task`, or
    /// `NotAuthorised` when it may not change it at all. `what` names the
    /// change for the error message.
    pub(crate) fn contributor(&self, task: &Task, what: &str) -> Result<Contributor, TaskError> {
        match self.actor() {
            Actor::Owner | Actor::System => Ok(Contributor::Authority),
            Actor::Employee(e) => {
                let assignee = task.assignee == Some(e);
                let manager = task.responsible_manager == Some(e);
                if manager && !assignee {
                    Ok(Contributor::Reviewer(e))
                } else if assignee || manager {
                    Ok(Contributor::Worker(e))
                } else {
                    Err(TaskError::NotAuthorised(format!(
                        "employee {e} may not {what} task \"{}\": it is neither assigned to them nor are they its responsible manager",
                        task.title
                    )))
                }
            }
        }
    }
}

impl TaskService {
    /// Whether this handle's actor may move `task` from its current status
    /// to `to` (see [`may_change_status`]). The owner and the system always
    /// may; the engine's own knock-on changes are not checked.
    pub(crate) fn check_status_change(&self, task: &Task, to: TaskStatus) -> Result<(), TaskError> {
        let who = self.contributor(task, "change the status of")?;
        if may_change_status(who, task.status, to) {
            return Ok(());
        }
        let (e, why) = match who {
            Contributor::Worker(e) => (
                e,
                "it is assigned to them, and that decision belongs to its responsible manager or the owner",
            ),
            Contributor::Reviewer(e) => (
                e,
                "they are its responsible manager, and starting the work belongs to its assignee",
            ),
            Contributor::Authority => unreachable!("authority may make every status change"),
        };
        Err(TaskError::NotAuthorised(format!(
            "employee {e} may not move task \"{}\" from {} to {to}: {why}",
            task.title, task.status
        )))
    }

    /// Whether this handle's actor may reassign `task` (assign, unassign).
    /// Only the owner, the system and the task's responsible manager when
    /// not also its assignee may.
    pub(crate) fn check_reassign(&self, task: &Task) -> Result<(), TaskError> {
        match self.contributor(task, "reassign")? {
            Contributor::Authority | Contributor::Reviewer(_) => Ok(()),
            Contributor::Worker(e) => Err(TaskError::NotAuthorised(format!(
                "employee {e} may not reassign task \"{}\": it is assigned to them; reassigning is for its responsible manager or the owner",
                task.title
            ))),
        }
    }
}

/// The status changes each capacity may make, on top of the transition
/// table (which is checked separately).
///
/// * [`Contributor::Authority`]: all of them.
/// * [`Contributor::Worker`] (the assignee): start or resume their own work
///   (to InProgress from Assigned, Ready, Waiting, Blocked or Testing), submit
///   it for testing or review, complete it from InProgress or Testing (the
///   evidence gate still decides, and a worker cannot add evidence), put it
///   on Waiting/Blocked, report it Failed, and hand it back or lift their own
///   hold (to Ready/Assigned from Assigned, InProgress, Waiting or Blocked).
///   Never: anything out of Reviewing other than Waiting/Blocked/Failed (the
///   review is the manager's), cancelling, pausing or resuming, triage back
///   to Backlog/Planned, or retrying a failed task.
/// * [`Contributor::Reviewer`] (the responsible manager who is not the
///   assignee): every change except starting the work, i.e. moving to
///   InProgress from anywhere but Reviewing or Testing (rejecting a review or
///   a test run back to work) or Paused (resuming a hold).
pub(crate) fn may_change_status(who: Contributor, from: TaskStatus, to: TaskStatus) -> bool {
    use TaskStatus::*;
    match who {
        Contributor::Authority => true,
        Contributor::Reviewer(_) => {
            to != InProgress || matches!(from, Reviewing | Testing | Paused)
        }
        Contributor::Worker(_) => {
            if from == Paused {
                return false;
            }
            match to {
                InProgress => matches!(from, Ready | Assigned | Waiting | Blocked | Testing),
                Testing => from == InProgress,
                Reviewing => matches!(from, InProgress | Testing),
                Completed => matches!(from, InProgress | Testing),
                Waiting | Blocked | Failed => true,
                Ready | Assigned => matches!(from, Assigned | InProgress | Waiting | Blocked),
                Backlog | Planned | Cancelled | Paused => false,
            }
        }
    }
}

/// Merge `incoming` into the stored result according to what `who` may author.
///
/// * `summary` and `deliverables` replace the stored ones when non-empty;
///   `completion_report`, `test_results` and `failure` when present.
/// * Evidence is added, never removed: an incoming entry identical to a
///   stored one is a no-op; a new entry supersedes stored entries for the same
///   criterion and kind that carry the *same* verifier (an author revising
///   their own verdict). A named reviewer's verdict is never superseded by
///   anyone else.
/// * A worker cannot add evidence nor change test results. (Reporting a
///   failure only ever blocks completion, so a worker may do that.)
/// * A reviewer's evidence is stamped with their id; they cannot record
///   evidence in someone else's name.
pub(crate) fn merge_result(
    stored: Option<&TaskResult>,
    incoming: TaskResult,
    who: Contributor,
) -> Result<TaskResult, TaskError> {
    let mut merged = stored.cloned().unwrap_or_default();
    if let Contributor::Worker(e) = who {
        let denied = |what: &str| {
            Err(TaskError::NotAuthorised(format!(
                "employee {e} works on this task and cannot record {what}: verification is recorded by reviewers, tests or the owner"
            )))
        };
        if incoming
            .evidence
            .iter()
            .any(|ev| !merged.evidence.contains(ev))
        {
            return denied("verification evidence");
        }
        if incoming
            .test_results
            .as_ref()
            .is_some_and(|t| merged.test_results.as_ref() != Some(t))
        {
            return denied("test results");
        }
    }
    if !incoming.summary.trim().is_empty() {
        merged.summary = incoming.summary;
    }
    if !incoming.deliverables.is_empty() {
        merged.deliverables = incoming.deliverables;
    }
    if incoming.completion_report.is_some() {
        merged.completion_report = incoming.completion_report;
    }
    if incoming.test_results.is_some() {
        merged.test_results = incoming.test_results;
    }
    if incoming.failure.is_some() {
        merged.failure = incoming.failure;
    }
    for mut ev in incoming.evidence {
        if merged.evidence.contains(&ev) {
            continue;
        }
        if let Contributor::Reviewer(e) = who {
            match ev.verified_by {
                None => ev.verified_by = Some(e),
                Some(v) if v == e => {}
                Some(other) => {
                    return Err(TaskError::NotAuthorised(format!(
                        "employee {e} cannot record evidence in the name of employee {other}"
                    )));
                }
            }
            if merged.evidence.contains(&ev) {
                continue;
            }
        }
        supersede(&mut merged.evidence, &ev, who);
        merged.evidence.push(ev);
    }
    Ok(merged)
}

/// Drop the stored entries that `new` revises: same criterion, same kind and
/// the same verifier, where that verifier is the one now speaking (a reviewer
/// revising their own verdict, or the owner/system revising an unattributed one).
fn supersede(evidence: &mut Vec<Evidence>, new: &Evidence, who: Contributor) {
    let may_revise = match who {
        Contributor::Authority => new.verified_by.is_none(),
        Contributor::Reviewer(e) => new.verified_by == Some(e),
        Contributor::Worker(_) => false,
    };
    if may_revise {
        evidence.retain(|old| {
            !(old.criterion_index == new.criterion_index
                && old.kind == new.kind
                && old.verified_by == new.verified_by)
        });
    }
}

#[cfg(test)]
mod tests;
