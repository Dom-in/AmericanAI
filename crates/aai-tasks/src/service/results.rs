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
//!   later recording, except that an author may revise their own verdict.

use super::TaskService;
use crate::actor::Actor;
use crate::error::TaskError;
use crate::model::{Evidence, Task, TaskResult};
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
mod tests {
    use super::*;
    use crate::model::{EvidenceKind, TestResults};

    fn ev(idx: usize, passed: bool, by: Option<EmployeeId>) -> Evidence {
        Evidence {
            criterion_index: Some(idx),
            kind: EvidenceKind::Review,
            description: "checked".into(),
            passed,
            verified_by: by,
            reference: None,
        }
    }

    #[test]
    fn worker_cannot_add_evidence_but_may_resend_what_is_stored() {
        let worker = EmployeeId::new();
        let reviewer = EmployeeId::new();
        let stored = TaskResult {
            evidence: vec![ev(0, true, Some(reviewer))],
            ..Default::default()
        };
        let resend = TaskResult {
            summary: "done".into(),
            evidence: stored.evidence.clone(),
            ..Default::default()
        };
        let merged = merge_result(Some(&stored), resend, Contributor::Worker(worker)).unwrap();
        assert_eq!(merged.evidence, stored.evidence);
        assert_eq!(merged.summary, "done");

        let forged = TaskResult {
            evidence: vec![ev(1, true, None)],
            ..Default::default()
        };
        assert!(matches!(
            merge_result(Some(&stored), forged, Contributor::Worker(worker)),
            Err(TaskError::NotAuthorised(_))
        ));
        let tests = TaskResult {
            test_results: Some(TestResults {
                passed: 9,
                ..Default::default()
            }),
            ..Default::default()
        };
        assert!(matches!(
            merge_result(Some(&stored), tests, Contributor::Worker(worker)),
            Err(TaskError::NotAuthorised(_))
        ));
    }

    #[test]
    fn omitting_evidence_never_drops_it() {
        let reviewer = EmployeeId::new();
        let stored = TaskResult {
            summary: "old".into(),
            evidence: vec![ev(0, true, Some(reviewer))],
            ..Default::default()
        };
        for who in [
            Contributor::Authority,
            Contributor::Worker(EmployeeId::new()),
            Contributor::Reviewer(EmployeeId::new()),
        ] {
            let merged = merge_result(
                Some(&stored),
                TaskResult {
                    summary: "new".into(),
                    ..Default::default()
                },
                who,
            )
            .unwrap();
            assert_eq!(merged.evidence, stored.evidence, "{who:?}");
            assert_eq!(merged.summary, "new");
        }
    }

    #[test]
    fn reviewer_evidence_is_stamped_and_only_self_revisable() {
        let a = EmployeeId::new();
        let b = EmployeeId::new();
        let first = merge_result(
            None,
            TaskResult {
                evidence: vec![ev(0, false, None)],
                ..Default::default()
            },
            Contributor::Reviewer(a),
        )
        .unwrap();
        assert_eq!(first.evidence, vec![ev(0, false, Some(a))]);
        // A revises their own verdict.
        let revised = merge_result(
            Some(&first),
            TaskResult {
                evidence: vec![ev(0, true, None)],
                ..Default::default()
            },
            Contributor::Reviewer(a),
        )
        .unwrap();
        assert_eq!(revised.evidence, vec![ev(0, true, Some(a))]);
        // The owner adds an unattributed verdict; A's stays.
        let owner = merge_result(
            Some(&revised),
            TaskResult {
                evidence: vec![ev(0, true, None)],
                ..Default::default()
            },
            Contributor::Authority,
        )
        .unwrap();
        assert_eq!(owner.evidence.len(), 2);
        // B cannot speak for A (resending A's stored verdict unchanged is harmless).
        assert!(matches!(
            merge_result(
                Some(&revised),
                TaskResult {
                    evidence: vec![ev(0, false, Some(a))],
                    ..Default::default()
                },
                Contributor::Reviewer(b),
            ),
            Err(TaskError::NotAuthorised(_))
        ));
    }

    #[test]
    fn authority_revises_unattributed_evidence_of_the_same_kind() {
        let stored = TaskResult {
            evidence: vec![ev(1, false, None)],
            ..Default::default()
        };
        let merged = merge_result(
            Some(&stored),
            TaskResult {
                evidence: vec![ev(1, true, None)],
                ..Default::default()
            },
            Contributor::Authority,
        )
        .unwrap();
        assert_eq!(merged.evidence, vec![ev(1, true, None)]);
    }
}
