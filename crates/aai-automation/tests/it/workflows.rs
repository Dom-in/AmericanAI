//! Definitions: CRUD, versioning, validation at save time, templates, errors.

use super::*;
use aai_core::CoreError;

fn two_step() -> WorkflowSpec {
    manual(
        "Two steps",
        vec![
            echo("first", json!({"n": 1})).then("second"),
            echo("second", json!({"from": "{{ steps.first.output.step }}"})),
        ],
    )
}

#[tokio::test]
async fn create_get_list_and_json_shape() {
    let f = Fx::new().await;
    let wf = f.create(two_step()).await;
    assert_eq!(wf.version, 1);
    assert_eq!(wf.created_at, f.now());
    assert_eq!(f.svc.get(wf.id).await.unwrap(), wf);
    assert_eq!(
        f.svc.list(&WorkflowFilter::default()).await.unwrap(),
        vec![wf.clone()]
    );
    assert!(
        f.svc
            .list(&WorkflowFilter {
                trigger: Some(TriggerKind::Schedule),
                ..Default::default()
            })
            .await
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        f.svc
            .list(&WorkflowFilter {
                enabled: Some(true),
                trigger: Some(TriggerKind::Manual),
                ..Default::default()
            })
            .await
            .unwrap()
            .len(),
        1
    );

    // The JSON a visual editor reads and writes: flat, tagged, no surprises.
    let j = serde_json::to_value(&wf).unwrap();
    assert_eq!(j["id"], json!(wf.id));
    assert_eq!(j["version"], 1);
    assert_eq!(j["schema_version"], 1);
    assert_eq!(j["name"], "Two steps");
    assert_eq!(j["trigger"], json!({"type": "manual"}));
    assert_eq!(j["entry"], "first");
    assert_eq!(j["concurrency"], "allow");
    assert_eq!(j["steps"][0]["id"], "first");
    assert_eq!(j["steps"][0]["type"], "action");
    assert_eq!(
        j["steps"][0]["action"],
        json!({"kind": "test.echo", "params": {"n": 1}})
    );
    assert_eq!(j["steps"][0]["next"], "second");
    assert_eq!(serde_json::from_value::<Workflow>(j).unwrap(), wf);
}

#[tokio::test]
async fn a_minimal_hand_written_definition_is_accepted() {
    let f = Fx::new().await;
    let spec: WorkflowSpec = serde_json::from_value(json!({
        "name": "From the editor",
        "trigger": {"type": "schedule", "schedule": {"kind": "weekdays", "time": "08:30", "timezone": "Europe/Warsaw"}},
        "entry": "check",
        "steps": [
            {"id": "check", "type": "branch", "condition": "trigger.payload.catch_up == false", "then": "work", "position": {"x": 10, "y": 20}},
            {"id": "work", "type": "action", "action": {"kind": "test.echo", "params": {"at": "{{ trigger.payload.scheduled_for }}"}}, "next": "pause"},
            {"id": "pause", "type": "delay", "seconds": 60, "next": "gate"},
            {"id": "gate", "type": "approval", "prompt": "Continue?", "next": "end", "on_reject": "end"},
            {"id": "end", "type": "stop", "outcome": "silent"}
        ]
    }))
    .unwrap();
    assert_eq!(f.svc.validate(&spec), vec![]);
    let wf = f.create(spec).await;
    assert!(wf.spec.enabled);
    assert_eq!(wf.spec.retry, RetryPolicy::default());
    assert_eq!(wf.spec.edges().len(), 5);
}

#[tokio::test]
async fn every_edit_creates_a_version_and_old_versions_stay_readable() {
    let f = Fx::new().await;
    let v1 = f.create(two_step()).await;

    f.advance(Duration::minutes(5));
    let mut changed = v1.spec.clone();
    changed.name = "Renamed".into();
    let v2 = f.svc.update(v1.id, changed.clone()).await.unwrap();
    assert_eq!(v2.version, 2);
    assert_eq!(v2.created_at, v1.created_at);
    assert_eq!(v2.updated_at, f.now());

    // Saving the same thing again is not an edit.
    assert_eq!(
        f.svc.update(v1.id, changed.clone()).await.unwrap().version,
        2
    );

    // Enabling/disabling is a switch, not a new definition.
    let off = f.svc.disable(v1.id).await.unwrap();
    assert_eq!((off.version, off.spec.enabled), (2, false));
    let mut only_enabled = changed.clone();
    only_enabled.enabled = true;
    let on = f.svc.update(v1.id, only_enabled).await.unwrap();
    assert_eq!((on.version, on.spec.enabled), (2, true));

    changed.steps[0] = echo("first", json!({"n": 2})).then("second");
    let v3 = f.svc.update(v1.id, changed).await.unwrap();
    assert_eq!(v3.version, 3);

    let versions = f.svc.versions(v1.id).await.unwrap();
    assert_eq!(
        versions.iter().map(|w| w.version).collect::<Vec<_>>(),
        [1, 2, 3]
    );
    assert_eq!(versions[0].spec.name, "Two steps");
    assert_eq!(f.svc.get_version(v1.id, 1).await.unwrap().spec, v1.spec);
    assert_eq!(f.svc.get(v1.id).await.unwrap(), v3);
    assert!(matches!(
        f.svc.get_version(v1.id, 9).await,
        Err(AutomationError::NotFound { .. })
    ));
}

#[tokio::test]
async fn saving_an_invalid_definition_reports_every_problem_and_stores_nothing() {
    let f = Fx::new().await;
    let mut spec = manual(
        "",
        vec![
            Step::action("a", "no.such.action", json!({})).then("ghost"),
            Step::action("b", "test.strict", json!({"title": 5})),
            Step::new(
                "c",
                StepKind::Branch {
                    condition: "payload.x >".into(),
                    then: None,
                    otherwise: None,
                },
            ),
        ],
    );
    spec.entry = "a".into();
    let err = f.svc.create(spec.clone()).await.unwrap_err();
    let AutomationError::Invalid(problems) = &err else {
        panic!("expected Invalid, got {err:?}")
    };
    let codes: Vec<&str> = problems.iter().map(|p| p.code.as_str()).collect();
    for code in [
        "empty_name",
        "unknown_action",
        "unknown_step",
        "invalid_params",
        "invalid_condition",
    ] {
        assert!(codes.contains(&code), "missing {code} in {codes:?}");
    }
    assert!(
        problems.iter().all(|p| p.severity == Severity::Error),
        "warnings are not part of a save error"
    );
    assert!(
        f.svc
            .list(&WorkflowFilter::default())
            .await
            .unwrap()
            .is_empty()
    );

    // The same check guards updates: a valid workflow cannot be edited into an invalid one.
    let wf = f.create(two_step()).await;
    assert!(matches!(
        f.svc.update(wf.id, spec).await,
        Err(AutomationError::Invalid(_))
    ));
    assert_eq!(f.svc.get(wf.id).await.unwrap().version, 1);

    // And it maps onto the shared error type.
    let core: CoreError = err.into();
    assert_eq!(core.code(), "invalid");
}

#[tokio::test]
async fn errors_convert_to_core_errors() {
    let f = Fx::new().await;
    let missing = f.svc.get(WorkflowId::new()).await.unwrap_err();
    assert_eq!(CoreError::from(missing).code(), "not_found");
    let conflict = f
        .svc
        .approve(
            f.start(&f.create(two_step()).await, json!({})).await,
            "me",
            None,
        )
        .await
        .unwrap_err();
    assert_eq!(CoreError::from(conflict).code(), "conflict");
    assert_eq!(
        CoreError::from(
            f.svc
                .cancel_run(WorkflowRunId::new(), "x")
                .await
                .unwrap_err()
        )
        .code(),
        "not_found"
    );
    assert_eq!(
        CoreError::from(
            f.svc
                .on_signal(&Signal::new("", json!({})))
                .await
                .unwrap_err()
        )
        .code(),
        "invalid"
    );
}

#[tokio::test]
async fn duplicate_makes_a_disabled_copy_with_its_own_webhook_token() {
    let f = Fx::new().await;
    let mut spec = two_step();
    spec.trigger = Trigger::Webhook {
        token: String::new(),
        secret_ref: Some("hook-secret".into()),
    };
    let original = f.create(spec).await;
    let Trigger::Webhook {
        token: original_token,
        ..
    } = &original.spec.trigger
    else {
        panic!()
    };
    assert_eq!(original_token.len(), 64, "a token was generated");

    let copy = f.svc.duplicate(original.id, None).await.unwrap();
    assert_ne!(copy.id, original.id);
    assert_eq!(copy.spec.name, "Two steps (copy)");
    assert!(!copy.spec.enabled);
    assert_eq!(copy.version, 1);
    let Trigger::Webhook {
        token: copy_token,
        secret_ref,
    } = &copy.spec.trigger
    else {
        panic!()
    };
    assert_ne!(copy_token, original_token);
    assert_eq!(secret_ref.as_deref(), Some("hook-secret"));
    assert_eq!(copy.spec.steps, original.spec.steps);

    // Tokens are unique: nobody can save a second workflow onto an existing URL.
    let mut clash = two_step();
    clash.trigger = Trigger::Webhook {
        token: original_token.clone(),
        secret_ref: None,
    };
    let AutomationError::Invalid(problems) = f.svc.create(clash).await.unwrap_err() else {
        panic!()
    };
    assert_eq!(problems[0].code, "duplicate_webhook_token");

    // An update that leaves the token empty keeps the URL stable.
    let mut edit = original.spec.clone();
    edit.name = "Renamed".into();
    if let Trigger::Webhook { token, .. } = &mut edit.trigger {
        token.clear();
    }
    let updated = f.svc.update(original.id, edit).await.unwrap();
    assert_eq!(updated.spec.trigger, original.spec.trigger);
}

#[tokio::test]
async fn deleting_cancels_unfinished_runs_and_keeps_history() {
    let f = Fx::new().await;
    let wf = f
        .create(manual(
            "Sleeper",
            vec![
                Step::new("wait", StepKind::Delay { seconds: 3600 }).then("after"),
                echo("after", json!({})),
            ],
        ))
        .await;
    let finished_wf = f.create(two_step()).await;
    let sleeping = f.start(&wf, json!({})).await;
    f.tick().await;
    assert_eq!(f.status(sleeping).await, RunStatus::Sleeping);

    f.svc.delete(wf.id).await.unwrap();
    assert!(matches!(
        f.svc.get(wf.id).await,
        Err(AutomationError::NotFound { .. })
    ));
    assert!(matches!(
        f.svc.delete(wf.id).await,
        Err(AutomationError::NotFound { .. })
    ));
    assert_eq!(
        f.svc.list(&WorkflowFilter::default()).await.unwrap(),
        vec![finished_wf]
    );

    let detail = f.svc.get_run(sleeping).await.unwrap();
    assert_eq!(detail.run.status, RunStatus::Cancelled);
    assert_eq!(detail.run.error.as_deref(), Some("workflow deleted"));
    assert_eq!(
        detail.workflow.unwrap().spec.name,
        "Sleeper",
        "history still shows what ran"
    );
    assert_eq!(f.svc.versions(wf.id).await.unwrap().len(), 1);

    // Nothing wakes up later.
    f.advance(Duration::hours(2));
    f.tick().await;
    assert_eq!(f.exec.count(), 0);
    assert!(matches!(
        f.svc.trigger_manually(wf.id, json!({}), None).await,
        Err(AutomationError::NotFound { .. })
    ));
}

#[tokio::test]
async fn templates_instantiate_only_against_a_catalog_that_has_their_actions() {
    let f = Fx::new().await;
    // The test catalog has none of the template actions.
    let err = f
        .svc
        .create_from_template("github-issue-to-task", None)
        .await
        .unwrap_err();
    let AutomationError::Invalid(problems) = err else {
        panic!("expected Invalid")
    };
    assert_eq!(
        problems
            .iter()
            .map(|p| (p.code.as_str(), p.path.as_str()))
            .collect::<Vec<_>>(),
        [
            ("unknown_action", "steps[create-task].action.kind"),
            ("unknown_action", "steps[assign].action.kind"),
        ]
    );
    assert!(
        f.svc
            .list(&WorkflowFilter::default())
            .await
            .unwrap()
            .is_empty(),
        "no broken workflow was left behind"
    );

    for action in templates::suggested_actions() {
        f.svc.catalog().register(action);
    }
    for template in templates::all() {
        let wf = f
            .svc
            .create_from_template(&template.key, None)
            .await
            .unwrap();
        assert!(!wf.spec.enabled, "templates start disabled for review");
        assert_eq!(wf.spec.name, template.name);
        f.svc.enable(wf.id).await.unwrap();
    }
    assert_eq!(
        f.svc
            .list(&WorkflowFilter {
                enabled: Some(true),
                ..Default::default()
            })
            .await
            .unwrap()
            .len(),
        8
    );
    assert!(matches!(
        f.svc.create_from_template("nope", None).await,
        Err(AutomationError::NotFound { .. })
    ));
}

#[tokio::test]
async fn enabling_revalidates_against_the_current_catalog() {
    let mut f = Fx::new().await;
    let mut spec = two_step();
    spec.enabled = false;
    let wf = f.create(spec).await;
    // "Restart" with an application build that no longer offers test.echo.
    f.parts.catalog = ActionCatalog::new();
    f.fresh_service();
    let err = f.svc.enable(wf.id).await.unwrap_err();
    assert!(
        matches!(err, AutomationError::Invalid(ref p) if p.iter().all(|p| p.code == "unknown_action")),
        "{err:?}"
    );
    assert!(!f.svc.get(wf.id).await.unwrap().spec.enabled);
}
