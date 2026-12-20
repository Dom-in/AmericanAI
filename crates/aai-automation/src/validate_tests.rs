use super::*;
use crate::action::ActionSpec;
use crate::model::{RetryPolicy, Step, StopOutcome};
use crate::schedule::Schedule;
use serde_json::json;

fn catalog() -> ActionCatalog {
    let c = ActionCatalog::new();
    c.register(ActionSpec::new("task.create", "Create a task").schema(json!({
            "type": "object", "required": ["title"], "properties": {"title": {"type": "string"}, "priority": {"type": "integer"}}
        })));
    c.register(ActionSpec::new("notify.owner", "Notify"));
    c
}

fn codes(problems: &[ValidationProblem]) -> Vec<(&str, &str)> {
    problems
        .iter()
        .map(|p| (p.code.as_str(), p.path.as_str()))
        .collect()
}

fn good() -> WorkflowSpec {
    WorkflowSpec::new(
        "Issue triage",
        Trigger::Event {
            kinds: vec![],
            topics: vec!["github.issue.opened".into()],
            filter: r#"payload.action == "opened""#.into(),
        },
        vec![
            Step::new(
                "is-bug",
                StepKind::Branch {
                    condition: r#"payload.labels contains "bug""#.into(),
                    then: Some("create".into()),
                    otherwise: None,
                },
            ),
            Step::action(
                "create",
                "task.create",
                json!({"title": "{{ payload.title }}", "priority": 2}),
            )
            .then("notify"),
            Step::action(
                "notify",
                "notify.owner",
                json!({"task": "{{ steps.create.output.id }}"}),
            ),
        ],
    )
}

#[test]
fn a_sound_definition_has_no_problems() {
    assert_eq!(validate(&good(), &catalog()), vec![]);
}

#[test]
fn all_problems_are_returned_at_once() {
    let mut spec = good();
    spec.name = "  ".into();
    spec.entry = "nowhere".into();
    spec.max_runs_per_hour = Some(0);
    spec.retry = RetryPolicy {
        max_attempts: 0,
        multiplier: 0.5,
        jitter: 2.0,
        initial_delay_secs: 10,
        max_delay_secs: 1,
    };
    spec.trigger = Trigger::Schedule {
        schedule: Schedule::cron("61 * * * *"),
    };
    spec.steps = vec![
            Step::action("create", "task.create", json!({"priority": "high", "note": "{{ steps.ghost.output }} {{ secrets.key }}", "bad": "{{ broken"}))
                .then("missing"),
            Step::action("create", "does.not.exist", json!({})),
            Step::new("bad id!", StepKind::Branch { condition: "payload.x ==".into(), then: None, otherwise: None }).then("create"),
            Step::new("wait", StepKind::WaitForEvent { kinds: vec![], topics: vec![], filter: "nope.x == 1".into(), timeout_secs: 0, on_timeout: None }),
            Step::new("when", StepKind::WaitUntil { at: "tomorrow".into() }),
            Step::new("ok", StepKind::Approval { prompt: "".into(), timeout_secs: Some(0), if_unanswered: Default::default(), on_reject: None }),
        ];
    let problems = validate(&spec, &catalog());
    let got: BTreeSet<&str> = problems.iter().map(|p| p.code.as_str()).collect();
    for code in [
        "empty_name",
        "unknown_entry",
        "invalid_limit",
        "invalid_retry",
        "invalid_schedule",
        "duplicate_step_id",
        "invalid_step_id",
        "unknown_step",
        "unknown_action",
        "invalid_params",
        "invalid_template",
        "unknown_root",
        "invalid_condition",
        "unused_next",
        "no_event_selected",
        "invalid_timeout",
        "invalid_timestamp",
        "empty_prompt",
    ] {
        assert!(
            got.contains(code),
            "expected a `{code}` problem in {problems:#?}"
        );
    }
    assert!(!is_acceptable(&problems));
    // Locations are specific enough to point at a field.
    let c = codes(&problems);
    assert!(c.contains(&("invalid_params", "steps[create].action.params.title")));
    assert!(c.contains(&("invalid_params", "steps[create].action.params.priority")));
    assert!(c.contains(&("unknown_step", "steps[create].next")));
    assert!(c.contains(&("unknown_step", "steps[create].action.params.note")));
    assert!(c.contains(&("unknown_root", "steps[create].action.params.note")));
    assert_eq!(
        c.iter()
            .filter(|(code, _)| *code == "invalid_retry")
            .count(),
        4
    );
}

#[test]
fn cycles_are_errors_and_unreachable_steps_are_warnings() {
    let mut spec = good();
    spec.steps = vec![
        Step::action("a", "notify.owner", json!({})).then("b"),
        Step::action("b", "notify.owner", json!({})).then("c"),
        Step::action("c", "notify.owner", json!({})).then("a"),
        Step::action("island", "notify.owner", json!({})),
    ];
    spec.entry = "a".into();
    let problems = validate(&spec, &catalog());
    assert!(
        problems
            .iter()
            .any(|p| p.code == "cycle" && p.severity == Severity::Error)
    );
    let unreachable: Vec<_> = problems
        .iter()
        .filter(|p| p.code == "unreachable")
        .collect();
    assert_eq!(unreachable.len(), 1);
    assert_eq!(unreachable[0].path, "steps[island]");
    assert_eq!(unreachable[0].severity, Severity::Warning);

    // A step pointing at itself is the smallest cycle.
    spec.steps = vec![Step::action("a", "notify.owner", json!({})).then("a")];
    assert!(
        validate(&spec, &catalog())
            .iter()
            .any(|p| p.code == "cycle")
    );

    // A diamond is not a cycle.
    spec.steps = vec![
        Step::new(
            "a",
            StepKind::Branch {
                condition: "payload.x == 1".into(),
                then: Some("b".into()),
                otherwise: Some("c".into()),
            },
        ),
        Step::action("b", "notify.owner", json!({})).then("d"),
        Step::action("c", "notify.owner", json!({})).then("d"),
        Step::new(
            "d",
            StepKind::Stop {
                outcome: StopOutcome::Silent,
                message: String::new(),
            },
        ),
    ];
    assert_eq!(validate(&spec, &catalog()), vec![]);
}

#[test]
fn warnings_alone_do_not_block_saving() {
    let mut spec = good();
    spec.trigger = Trigger::Webhook {
        token: "a".repeat(40),
        secret_ref: None,
    };
    let problems = validate(&spec, &catalog());
    assert_eq!(
        codes(&problems),
        [("unsigned_webhook", "trigger.secret_ref")]
    );
    assert!(is_acceptable(&problems));

    spec.trigger = Trigger::Webhook {
        token: "short".into(),
        secret_ref: Some(" ".into()),
    };
    let problems = validate(&spec, &catalog());
    assert_eq!(
        codes(&problems),
        [
            ("invalid_webhook_token", "trigger.token"),
            ("invalid_secret_ref", "trigger.secret_ref")
        ]
    );
}

#[test]
fn event_filters_may_only_read_the_event() {
    let mut spec = good();
    spec.trigger = Trigger::Event {
        kinds: vec![aai_core::EventKind::TaskCreated],
        topics: vec![],
        filter: "steps.create.output.id == 1".into(),
    };
    assert_eq!(
        codes(&validate(&spec, &catalog())),
        [("unknown_root", "trigger.filter")]
    );
    spec.trigger = Trigger::Event {
        kinds: vec![],
        topics: vec![],
        filter: Condition::always(),
    };
    assert_eq!(
        codes(&validate(&spec, &catalog())),
        [("no_event_selected", "trigger")]
    );
}

#[test]
fn statically_pointless_conditions_are_flagged() {
    let mut spec = good();
    spec.steps[0] = Step::new(
        "is-bug",
        StepKind::Branch {
            condition: r#"payload.n > "x" and 5"#.into(),
            then: Some("create".into()),
            otherwise: None,
        },
    );
    let problems = validate(&spec, &catalog());
    assert!(problems.iter().all(|p| p.code == "condition_type"));
    assert_eq!(problems.len(), 1, "{problems:?}");
}
