use super::*;
use crate::model::StepKind;

fn hook(event: OwnerEvent, action: HookAction) -> HookSpec {
    HookSpec {
        name: "Tell me".into(),
        company: None,
        event,
        action,
        max_runs_per_hour: None,
    }
}

fn notify() -> HookAction {
    HookAction::Notify {
        title: "Done: {{ trigger.event.summary }}".into(),
        body: None,
    }
}

#[test]
fn every_owner_event_round_trips_through_its_trigger() {
    for e in OwnerEvent::ALL {
        assert_eq!(OwnerEvent::of(&e.trigger()), Some(e), "{e:?}");
        let Trigger::Event { topics, filter, .. } = e.trigger() else {
            panic!("not an event trigger");
        };
        assert_eq!(topics, vec![e.topic().to_string()]);
        filter.parse().expect("filter parses");
    }
    assert_eq!(OwnerEvent::of(&Trigger::Manual), None);
}

#[test]
fn task_done_matches_only_completed_tasks() {
    let Trigger::Event { filter, .. } = OwnerEvent::TaskDone.trigger() else {
        unreachable!()
    };
    let doc = |to: &str| json!({"event": {"topic": "task_status_changed"}, "payload": {"to": to}});
    assert!(filter.eval(&doc("completed")).unwrap());
    assert!(!filter.eval(&doc("in_progress")).unwrap());
    let signal = json!({"event": {"topic": "task.done"}, "payload": {}});
    assert!(filter.eval(&signal).unwrap());
}

#[test]
fn a_hook_becomes_a_capped_one_step_workflow_that_starts_off() {
    let spec = hook(OwnerEvent::CiFailed, notify()).to_workflow().unwrap();
    assert!(!spec.enabled);
    assert_eq!(spec.max_runs_per_hour, Some(DEFAULT_HOOK_RUNS_PER_HOUR));
    assert_eq!(spec.max_runs_per_day, Some(DEFAULT_HOOK_RUNS_PER_DAY));
    assert_eq!(spec.steps.len(), 1);
    let StepKind::Action { action, .. } = &spec.steps[0].kind else {
        panic!("not an action");
    };
    assert_eq!(action.kind, "notify.owner");
    assert_eq!(OwnerEvent::of(&spec.trigger), Some(OwnerEvent::CiFailed));

    let start = hook(
        OwnerEvent::TaskDone,
        HookAction::StartAutomation {
            workflow_id: WorkflowId::new(),
        },
    )
    .to_workflow()
    .unwrap();
    let StepKind::Action { action, .. } = &start.steps[0].kind else {
        unreachable!()
    };
    assert_eq!(action.kind, START_AUTOMATION);
}

#[test]
fn bad_hooks_are_refused() {
    let mut h = hook(OwnerEvent::TaskDone, notify());
    h.name = "  ".into();
    assert!(h.to_workflow().is_err());
    let mut h = hook(OwnerEvent::TaskDone, notify());
    h.max_runs_per_hour = Some(0);
    assert!(h.to_workflow().is_err());
    h.max_runs_per_hour = Some(MAX_HOOK_RUNS_PER_HOUR + 1);
    assert!(h.to_workflow().is_err());
    let h = hook(
        OwnerEvent::TaskDone,
        HookAction::Notify {
            title: "".into(),
            body: None,
        },
    );
    assert!(h.to_workflow().is_err());
    let h = hook(
        OwnerEvent::TaskDone,
        HookAction::PostWebhook {
            url: "https://example.test/hook".into(),
            secret_ref: Some("account.openai".into()),
        },
    );
    assert!(h.to_workflow().is_err(), "only automation.* secrets");
}

#[test]
fn webhook_urls_are_https_or_this_computer() {
    for ok in [
        "https://hooks.example.test/x",
        "http://127.0.0.1:8080/hook",
        "http://localhost/hook",
        "http://[::1]:9000/",
    ] {
        assert!(check_webhook_url(ok).is_ok(), "{ok}");
    }
    for bad in [
        "http://example.test/hook",
        "ftp://example.test/",
        "https://user:pw@example.test/",
        "https://exa mple.test/",
        "example.test/hook",
        "https://",
        "",
    ] {
        assert!(check_webhook_url(bad).is_err(), "{bad}");
    }
}

#[test]
fn the_chain_is_read_from_the_payload() {
    let a = WorkflowId::new();
    let b = WorkflowId::new();
    let payload = json!({"hook_chain": [a.to_string(), b.to_string(), "junk"]});
    assert_eq!(hook_chain(&payload), vec![a, b]);
    assert!(hook_chain(&json!({})).is_empty());
}

#[test]
fn hook_actions_do_not_wake_a_model_and_the_webhook_is_gated() {
    let specs = hook_action_specs();
    assert!(specs.iter().all(|s| !s.uses_model));
    let post = specs.iter().find(|s| s.kind == POST_WEBHOOK).unwrap();
    assert_eq!(post.risk, RiskLevel::Medium);
    assert!(!post.idempotent);
}
