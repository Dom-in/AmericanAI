use super::*;

#[test]
fn backoff_grows_exponentially_and_is_capped() {
    let p = RetryPolicy {
        max_attempts: 10,
        initial_delay_secs: 10,
        multiplier: 2.0,
        max_delay_secs: 60,
        jitter: 0.0,
    };
    let secs: Vec<i64> = (1..=5)
        .map(|a| p.delay_after(a, 0.5).num_seconds())
        .collect();
    assert_eq!(secs, [10, 20, 40, 60, 60]);
}

#[test]
fn jitter_stays_within_its_band() {
    let p = RetryPolicy {
        max_attempts: 3,
        initial_delay_secs: 100,
        multiplier: 2.0,
        max_delay_secs: 1000,
        jitter: 0.25,
    };
    assert_eq!(p.delay_after(1, 0.0).num_seconds(), 75);
    assert_eq!(p.delay_after(1, 0.5).num_seconds(), 100);
    assert_eq!(p.delay_after(1, 1.0).num_seconds(), 125);
    // Out-of-range inputs are clamped rather than producing negative waits.
    assert_eq!(p.delay_after(1, 7.0).num_seconds(), 125);
    let wild = RetryPolicy {
        jitter: 9.0,
        multiplier: -3.0,
        ..p
    };
    assert!(wild.delay_after(4, 0.0).num_seconds() >= 0);
    assert!(
        RetryPolicy {
            initial_delay_secs: u64::MAX,
            max_delay_secs: u64::MAX,
            ..RetryPolicy::default()
        }
        .delay_after(99, 1.0)
            > chrono::Duration::zero()
    );
}

#[test]
fn edges_are_derived_from_step_exits() {
    let spec = WorkflowSpec::new(
        "w",
        Trigger::Manual,
        vec![
            Step::new(
                "check",
                StepKind::Branch {
                    condition: "payload.ok".into(),
                    then: Some("do".into()),
                    otherwise: None,
                },
            ),
            Step::action("do", "x.y", Value::Null).then("gate"),
            Step::new(
                "gate",
                StepKind::Approval {
                    prompt: "ok?".into(),
                    timeout_secs: None,
                    if_unanswered: Default::default(),
                    on_reject: Some("end".into()),
                },
            )
            .then("end"),
            Step::new(
                "end",
                StepKind::Stop {
                    outcome: StopOutcome::Success,
                    message: String::new(),
                },
            ),
        ],
    );
    let edges: Vec<_> = spec
        .edges()
        .into_iter()
        .map(|e| (e.from, e.to, e.label))
        .collect();
    assert_eq!(
        edges,
        vec![
            ("check".into(), "do".into(), EdgeLabel::Then),
            ("do".into(), "gate".into(), EdgeLabel::Next),
            ("gate".into(), "end".into(), EdgeLabel::Next),
            ("gate".into(), "end".into(), EdgeLabel::OnReject),
        ]
    );
}
