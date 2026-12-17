//! The readiness rule: what status a not-yet-started task *should* have given
//! the state of its dependencies.
//!
//! One pure function used both incrementally (after a task changes status) and
//! for the full recomputation after a restart, so the two can never disagree.

use crate::model::{ReasonSource, StatusReason};
use crate::status::TaskStatus;
use aai_core::id::TaskId;

/// A direct dependency as the rule sees it.
#[derive(Debug, Clone, Copy)]
pub struct DependencyView<'a> {
    pub id: TaskId,
    pub title: &'a str,
    pub status: TaskStatus,
}

/// A status correction the readiness rule asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Adjustment {
    pub to: TaskStatus,
    pub reason: Option<StatusReason>,
}

/// Decide whether a task's status must change because of its dependencies.
///
/// * Only tasks whose work has not started are ever touched.
/// * A manual hold (Waiting/Blocked with a caller-supplied reason) is never
///   lifted automatically; a broken dependency still turns a manual *wait*
///   into Blocked.
/// * Any Failed/Cancelled dependency => Blocked, naming the culprits.
/// * All dependencies Completed (and at least one exists) => Ready.
/// * Dependencies still in flight => a Ready task falls back to Planned, and a
///   task that was Blocked only because of a since-repaired dependency
///   returns to Planned.
/// * A task the engine parked (Blocked or demoted to Planned for a dependency
///   reason) whose dependencies have since all been removed => Ready.
///
/// `Ready` in the returned adjustment means "startable"; the service turns it
/// into Assigned when the task already has an owner.
pub fn evaluate(
    status: TaskStatus,
    reason: Option<&StatusReason>,
    deps: &[DependencyView<'_>],
) -> Option<Adjustment> {
    use TaskStatus::*;
    if !status.is_pre_work() {
        return None;
    }
    let source = reason.map(|r| r.source);
    let manual_hold = matches!(status, Waiting | Blocked) && source == Some(ReasonSource::Manual);
    let dependency_block = status == Blocked && source == Some(ReasonSource::Dependency);

    let broken: Vec<&DependencyView<'_>> = deps.iter().filter(|d| d.status.is_broken()).collect();
    if !broken.is_empty() {
        let message = broken_message(&broken);
        return match status {
            Blocked if manual_hold => None,
            // Already blocked: only refresh the explanation if the culprits changed.
            Blocked
                if reason.is_some_and(|r| {
                    r.source == ReasonSource::Dependency && r.message == message
                }) =>
            {
                None
            }
            _ => Some(Adjustment {
                to: Blocked,
                reason: Some(StatusReason::dependency(message)),
            }),
        };
    }

    let pending = deps.iter().filter(|d| d.status != Completed).count();
    if pending > 0 {
        return (status == Ready || dependency_block).then(|| Adjustment {
            to: Planned,
            reason: Some(StatusReason::dependency(format!(
                "waiting on {pending} incomplete dependenc{}",
                if pending == 1 { "y" } else { "ies" }
            ))),
        });
    }

    // Every dependency (if any) is complete. Promote when the dependencies were
    // what held the task back: it has some, or the engine itself parked it.
    let promote = status != Ready
        && !manual_hold
        && (!deps.is_empty() || source == Some(ReasonSource::Dependency));
    promote.then_some(Adjustment {
        to: Ready,
        reason: None,
    })
}

fn broken_message(broken: &[&DependencyView<'_>]) -> String {
    let list = broken
        .iter()
        .map(|d| format!("\"{}\" ({})", d.title, d.status))
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "blocked by {} that cannot complete: {list}",
        if broken.len() == 1 {
            "a dependency"
        } else {
            "dependencies"
        }
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use TaskStatus::*;

    fn deps(statuses: &[TaskStatus]) -> Vec<DependencyView<'static>> {
        statuses
            .iter()
            .map(|s| DependencyView {
                id: TaskId::new(),
                title: "dep",
                status: *s,
            })
            .collect()
    }

    #[test]
    fn tasks_without_dependencies_are_left_alone() {
        for s in TaskStatus::ALL {
            assert_eq!(evaluate(s, None, &[]), None, "{s}");
        }
        let manual = StatusReason::manual("awaiting legal");
        assert_eq!(evaluate(Blocked, Some(&manual), &[]), None);
    }

    #[test]
    fn completed_dependencies_promote_unstarted_tasks() {
        let d = deps(&[Completed, Completed]);
        for s in [Backlog, Planned, Waiting, Blocked] {
            assert_eq!(
                evaluate(s, None, &d),
                Some(Adjustment {
                    to: Ready,
                    reason: None
                }),
                "{s}"
            );
        }
        assert_eq!(evaluate(Ready, None, &d), None);
    }

    #[test]
    fn started_or_finished_tasks_are_never_adjusted() {
        for s in [
            Assigned, InProgress, Reviewing, Testing, Completed, Failed, Cancelled,
        ] {
            assert_eq!(evaluate(s, None, &deps(&[Completed])), None, "{s}");
            assert_eq!(evaluate(s, None, &deps(&[Failed])), None, "{s}");
        }
    }

    #[test]
    fn manual_holds_survive_dependency_completion() {
        let manual = StatusReason::manual("waiting for the customer");
        let d = deps(&[Completed]);
        assert_eq!(evaluate(Waiting, Some(&manual), &d), None);
        assert_eq!(evaluate(Blocked, Some(&manual), &d), None);
    }

    #[test]
    fn broken_dependency_blocks_with_a_named_reason() {
        let d = [
            DependencyView {
                id: TaskId::new(),
                title: "Design schema",
                status: Failed,
            },
            DependencyView {
                id: TaskId::new(),
                title: "Other",
                status: Completed,
            },
        ];
        for s in [Backlog, Planned, Ready, Waiting] {
            let adj = evaluate(s, None, &d).unwrap();
            assert_eq!(adj.to, Blocked);
            let reason = adj.reason.unwrap();
            assert_eq!(reason.source, ReasonSource::Dependency);
            assert!(
                reason.message.contains("\"Design schema\" (failed)"),
                "{}",
                reason.message
            );
        }
        // Idempotent once applied.
        let applied = evaluate(Planned, None, &d).unwrap();
        assert_eq!(evaluate(Blocked, applied.reason.as_ref(), &d), None);
        // A manual block is not relabelled.
        assert_eq!(
            evaluate(Blocked, Some(&StatusReason::manual("x")), &d),
            None
        );
    }

    #[test]
    fn repaired_dependency_unblocks_back_to_planned() {
        let blocked = StatusReason::dependency(
            "blocked by a dependency that cannot complete: \"x\" (failed)",
        );
        let adj = evaluate(Blocked, Some(&blocked), &deps(&[Ready])).unwrap();
        assert_eq!(adj.to, Planned);
        // And is stable afterwards.
        assert_eq!(
            evaluate(Planned, adj.reason.as_ref(), &deps(&[Ready])),
            None
        );
    }

    #[test]
    fn ready_with_pending_dependencies_is_demoted() {
        let adj = evaluate(Ready, None, &deps(&[Completed, InProgress])).unwrap();
        assert_eq!(adj.to, Planned);
        assert!(
            adj.reason
                .unwrap()
                .message
                .contains("1 incomplete dependency")
        );
        for s in [Backlog, Planned, Waiting, Blocked] {
            assert_eq!(evaluate(s, None, &deps(&[InProgress])), None, "{s}");
        }
    }

    #[test]
    fn dependency_block_lifts_when_the_dependency_is_removed() {
        let blocked = StatusReason::dependency("blocked by ...");
        assert_eq!(
            evaluate(Blocked, Some(&blocked), &[]),
            Some(Adjustment {
                to: Ready,
                reason: None
            })
        );
    }
}
