use super::*;

/// The full transition matrix, written out independently of `allowed_next`
/// so a careless edit to either side fails the test. Rows are `from`,
/// columns follow `TaskStatus::ALL`.
const MATRIX: [(TaskStatus, [u8; 13]); 13] = [
    //             Bk Pl Rd As IP Wt Bl Rv Ts Co Fa Ca Pa
    (Backlog, [0, 1, 1, 0, 0, 1, 1, 0, 0, 0, 0, 1, 1]),
    (Planned, [1, 0, 1, 0, 0, 1, 1, 0, 0, 0, 0, 1, 1]),
    (Ready, [1, 1, 0, 1, 1, 1, 1, 0, 0, 0, 0, 1, 1]),
    (Assigned, [0, 0, 1, 0, 1, 1, 1, 0, 0, 0, 1, 1, 1]),
    (InProgress, [0, 0, 1, 1, 0, 1, 1, 1, 1, 1, 1, 1, 1]),
    (Waiting, [1, 1, 1, 1, 1, 0, 1, 0, 0, 0, 1, 1, 1]),
    (Blocked, [1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 1, 1, 1]),
    (Reviewing, [0, 0, 0, 0, 1, 1, 1, 0, 1, 1, 1, 1, 1]),
    (Testing, [0, 0, 0, 0, 1, 1, 1, 1, 0, 1, 1, 1, 1]),
    (Completed, [0; 13]),
    (Failed, [0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0]),
    (Cancelled, [0; 13]),
    (Paused, [1, 1, 1, 1, 1, 1, 1, 1, 1, 0, 0, 1, 0]),
];

#[test]
fn transition_table_matches_the_exhaustive_matrix() {
    assert_eq!(MATRIX.len(), TaskStatus::ALL.len());
    for (from, row) in MATRIX {
        for (i, to) in TaskStatus::ALL.into_iter().enumerate() {
            assert_eq!(from.can_transition_to(to), row[i] == 1, "{from} -> {to}");
        }
    }
}

#[test]
fn terminal_states_have_no_exits_and_no_self_transitions_exist() {
    for s in TaskStatus::ALL {
        assert!(!s.can_transition_to(s), "{s} must not transition to itself");
        assert_eq!(s.is_terminal(), s.allowed_next().is_empty(), "{s}");
    }
    assert!(Completed.is_terminal() && Cancelled.is_terminal());
    assert!(!Failed.is_terminal());
}

#[test]
fn failed_can_only_be_retried_or_cancelled() {
    assert_eq!(Failed.allowed_next(), &[Ready, Cancelled]);
}

#[test]
fn completion_is_only_reachable_from_work_states() {
    for s in TaskStatus::ALL {
        let expected = matches!(s, InProgress | Reviewing | Testing);
        assert_eq!(s.can_transition_to(Completed), expected, "{s}");
    }
}

#[test]
fn every_non_terminal_status_can_be_cancelled() {
    for s in TaskStatus::ALL.into_iter().filter(|s| !s.is_terminal()) {
        assert!(s.can_transition_to(Cancelled), "{s}");
    }
}

#[test]
fn status_classes_partition_sensibly() {
    for s in TaskStatus::ALL {
        let classes = [
            s.is_pre_work(),
            s.is_active(),
            s.is_terminal(),
            s == Failed,
            s.is_held(),
        ];
        assert_eq!(
            classes.iter().filter(|c| **c).count(),
            1,
            "{s} must be in exactly one class"
        );
    }
}

#[test]
fn string_forms_match_serde_and_roundtrip() {
    for s in TaskStatus::ALL {
        assert_eq!(
            serde_json::to_value(s).unwrap(),
            serde_json::Value::String(s.as_str().into())
        );
        assert_eq!(s.as_str().parse::<TaskStatus>().unwrap(), s);
    }
    for s in ProjectStatus::ALL {
        assert_eq!(
            serde_json::to_value(s).unwrap(),
            serde_json::Value::String(s.as_str().into())
        );
        assert_eq!(s.as_str().parse::<ProjectStatus>().unwrap(), s);
    }
    for p in Priority::ALL {
        assert_eq!(
            serde_json::to_value(p).unwrap(),
            serde_json::Value::String(p.as_str().into())
        );
        assert_eq!(p.as_str().parse::<Priority>().unwrap(), p);
    }
    assert!("nonsense".parse::<TaskStatus>().is_err());
}

#[test]
fn paused_is_a_hold_that_only_resumes_or_cancels() {
    // Everything that is in motion (or could be set in motion) can be paused.
    for s in TaskStatus::ALL {
        let expected = !s.is_terminal() && s != Failed && s != Paused;
        assert_eq!(s.can_pause(), expected, "{s}");
        // A pause can return to exactly the statuses it can be entered from.
        assert_eq!(
            Paused.can_transition_to(s),
            expected || s == Cancelled,
            "{s}"
        );
    }
    // It is not work the readiness engine may move, not capacity, not finished.
    assert!(!Paused.is_pre_work() && !Paused.is_active() && !Paused.is_terminal());
    assert!(!Paused.is_broken() && !Paused.requires_complete_dependencies());
    assert!(!Paused.can_transition_to(Completed));
    // Work statuses are the active ones minus Assigned.
    for s in TaskStatus::ALL {
        assert_eq!(s.is_work(), s.is_active() && s != Assigned, "{s}");
    }
}

#[test]
fn project_transitions() {
    use ProjectStatus as P;
    assert!(P::Planning.can_transition_to(P::Active));
    assert!(!P::Planning.can_transition_to(P::Completed));
    assert!(P::Completed.can_transition_to(P::Active));
    assert!(P::Cancelled.allowed_next().is_empty());
    assert!(
        Priority::Critical > Priority::High
            && Priority::High > Priority::Normal
            && Priority::Normal > Priority::Low
    );
}
