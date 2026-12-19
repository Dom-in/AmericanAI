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
fn status_rules_split_work_from_decisions() {
    use TaskStatus::*;
    let worker = Contributor::Worker(EmployeeId::new());
    let reviewer = Contributor::Reviewer(EmployeeId::new());
    for (from, to) in [
        (Assigned, InProgress),
        (InProgress, Reviewing),
        (InProgress, Testing),
        (Testing, Reviewing),
        (Testing, InProgress),
        (InProgress, Blocked),
        (Blocked, InProgress),
        (InProgress, Waiting),
        (InProgress, Failed),
        (InProgress, Ready),
        (InProgress, Completed),
    ] {
        assert!(may_change_status(worker, from, to), "worker {from} -> {to}");
    }
    for (from, to) in [
        (Reviewing, Completed),
        (Reviewing, InProgress),
        (Reviewing, Testing),
        (InProgress, Cancelled),
        (InProgress, Paused),
        (Paused, InProgress),
        (Failed, Ready),
        (Ready, Backlog),
        (Backlog, Planned),
    ] {
        assert!(
            !may_change_status(worker, from, to),
            "worker {from} -> {to}"
        );
        assert!(
            may_change_status(reviewer, from, to),
            "reviewer {from} -> {to}"
        );
    }
    for from in [Ready, Assigned, Waiting, Blocked] {
        assert!(
            !may_change_status(reviewer, from, InProgress),
            "reviewer {from} -> in_progress"
        );
    }
    for from in TaskStatus::ALL {
        for to in TaskStatus::ALL {
            assert!(may_change_status(Contributor::Authority, from, to));
        }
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
