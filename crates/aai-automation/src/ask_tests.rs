use super::*;
use crate::condition::Condition;
use crate::model::Trigger;
use serde_json::json;

fn act(id: &str) -> Step {
    Step::action(id, "test.echo", json!({}))
}

fn ask(question: &str, if_unanswered: Unanswered) -> AskStep {
    AskStep {
        question: question.into(),
        if_unanswered,
    }
}

/// a -> check -> (send | send); send is reached by both exits.
fn branching() -> WorkflowSpec {
    let check = StepKind::Branch {
        condition: Condition::default(),
        then: Some("send".into()),
        otherwise: Some("send".into()),
    };
    WorkflowSpec::new(
        "W",
        Trigger::Manual,
        vec![
            act("a").then("check"),
            Step::new("check", check),
            act("send"),
        ],
    )
}

#[test]
fn every_way_to_the_step_leads_through_the_question() {
    let mut spec = branching();
    let original = spec.clone();
    set(&mut spec, "send", &ask(" Send it? ", Unanswered::Wait)).unwrap();
    let into_send: Vec<String> = spec
        .edges()
        .into_iter()
        .filter(|e| e.to == "send")
        .map(|e| e.from)
        .collect();
    assert_eq!(into_send, ["ask-send"]);
    let gate = before(&spec, "send").unwrap();
    assert!(matches!(&gate.kind,
        StepKind::Approval { prompt, timeout_secs: None, on_reject: None, .. } if prompt == "Send it?"));

    assert!(remove(&mut spec, "send"));
    assert_eq!(spec, original, "taking it out leaves no trace");
    assert!(!remove(&mut spec, "send"));
}

#[test]
fn the_first_step_can_be_asked_about() {
    let mut spec = branching();
    set(
        &mut spec,
        "a",
        &ask("Start?", Unanswered::Deny { hours: 2 }),
    )
    .unwrap();
    assert_eq!(spec.entry, "ask-a");
    assert!(before(&spec, "a").is_some());
    assert!(remove(&mut spec, "a"));
    assert_eq!(spec.entry, "a");
}

#[test]
fn asking_again_changes_the_question_in_place() {
    let mut spec = branching();
    set(&mut spec, "send", &ask("One?", Unanswered::Wait)).unwrap();
    let count = spec.steps.len();
    set(
        &mut spec,
        "send",
        &ask("Two?", Unanswered::Remind { hours: 3 }),
    )
    .unwrap();
    assert_eq!(spec.steps.len(), count);
    let StepKind::Approval {
        prompt,
        timeout_secs,
        if_unanswered,
        ..
    } = &before(&spec, "send").unwrap().kind
    else {
        panic!("not a question");
    };
    assert_eq!(
        (prompt.as_str(), *timeout_secs, *if_unanswered),
        ("Two?", Some(10_800), IfUnanswered::Remind)
    );
}

#[test]
fn a_question_that_covers_only_one_way_does_not_count() {
    let mut spec = branching();
    set(&mut spec, "send", &ask("Send?", Unanswered::Wait)).unwrap();
    // A second way in, past the question.
    spec.steps[0].next = Some("send".into());
    assert!(before(&spec, "send").is_none());
    set(&mut spec, "send", &ask("Really?", Unanswered::Wait)).unwrap();
    assert!(before(&spec, "send").is_some());

    // A question whose "no" leads to the step as well guards nothing.
    let mut spec = branching();
    set(&mut spec, "send", &ask("Send?", Unanswered::Wait)).unwrap();
    for s in &mut spec.steps {
        if let StepKind::Approval { on_reject, .. } = &mut s.kind {
            *on_reject = Some("send".into());
        }
    }
    assert!(before(&spec, "send").is_none());
}

#[test]
fn unusable_questions_are_refused_and_change_nothing() {
    let mut spec = branching();
    let original = spec.clone();
    for (step, a) in [
        ("send", ask("  ", Unanswered::Wait)),
        ("send", ask(&"x".repeat(501), Unanswered::Wait)),
        ("send", ask("Ok?", Unanswered::Remind { hours: 0 })),
        (
            "send",
            ask(
                "Ok?",
                Unanswered::Deny {
                    hours: MAX_HOURS + 1,
                },
            ),
        ),
        ("check", ask("Ok?", Unanswered::Wait)),
        ("nowhere", ask("Ok?", Unanswered::Wait)),
    ] {
        assert!(set(&mut spec, step, &a).is_err(), "{step}: {a:?}");
    }
    assert_eq!(spec, original);
}

#[test]
fn no_wire_form_means_approve() {
    for word in ["approve", "allow", "yes"] {
        assert!(serde_json::from_value::<IfUnanswered>(json!(word)).is_err());
        assert!(serde_json::from_value::<Unanswered>(json!({"type": word, "hours": 1})).is_err());
    }
    // Definitions saved before the choice existed keep denying.
    let old: StepKind =
        serde_json::from_value(json!({"type": "approval", "prompt": "Go?", "timeout_secs": 60}))
            .unwrap();
    assert!(matches!(
        old,
        StepKind::Approval {
            if_unanswered: IfUnanswered::Deny,
            ..
        }
    ));
}
