//! Automation health: failure streaks, incidents with acknowledgement, the
//! summary, and the per-automation model pin.

use super::*;

fn failed_payloads(rx: &mut tokio::sync::broadcast::Receiver<Event>) -> Vec<Value> {
    drain(rx)
        .into_iter()
        .filter(|e| e.kind == EventKind::WorkflowFailed)
        .map(|e| e.payload)
        .collect()
}

/// Start the workflow by hand and drive it to the end.
async fn run_once(f: &Fx, wf: &Workflow) -> WorkflowRunId {
    f.advance(Duration::minutes(1));
    let run = f.start(wf, json!({})).await;
    f.tick().await;
    run
}

#[tokio::test]
async fn repeated_errors_are_one_incident_and_a_success_resolves_it() {
    let f = Fx::new().await;
    let wf = f
        .create(manual("Fetch", vec![echo("fetch", json!({}))]))
        .await;
    let mut rx = f.bus.subscribe();
    f.exec.script(
        "fetch",
        vec![
            fail("HTTP 503 from https://api.example.com after 3 s", false),
            fail("HTTP 502 from https://api.example.com after 7 s", false),
            fail("credentials 'abc' rejected", false),
        ],
    );
    for _ in 0..3 {
        let run = run_once(&f, &wf).await;
        assert_eq!(f.status(run).await, RunStatus::Failed);
    }

    let events = failed_payloads(&mut rx);
    let field = |k: &str| events.iter().map(|p| p[k].clone()).collect::<Vec<_>>();
    assert_eq!(field("failure_streak"), [json!(1), json!(2), json!(3)]);
    assert_eq!(
        field("incident_new"),
        [json!(true), json!(false), json!(true)],
        "the owner is told once per incident, not once per failure"
    );
    assert_eq!(
        field("needs_attention"),
        [json!(false), json!(false), json!(true)]
    );
    assert_eq!(events[0]["incident_id"], events[1]["incident_id"]);

    let health = f.svc.health(wf.id).await.unwrap();
    assert_eq!(health.failure_streak, 3);
    assert_eq!(health.status, HealthStatus::NeedsAttention);
    assert_eq!(
        health.last_error.as_deref(),
        Some("credentials 'abc' rejected")
    );
    assert_eq!(health.open_incidents.len(), 2);
    let [newest, older] = &health.open_incidents[..] else {
        panic!()
    };
    assert_eq!(newest.signature, "credentials '…' rejected");
    assert_eq!(older.occurrences, 2);
    assert_eq!(older.failed_step.as_deref(), Some("fetch"));
    assert_eq!(
        older.last_error,
        "HTTP 502 from https://api.example.com after 7 s"
    );
    assert!(older.first_seen_at < older.last_seen_at);

    let run = run_once(&f, &wf).await;
    assert_eq!(f.status(run).await, RunStatus::Succeeded);
    let health = f.svc.health(wf.id).await.unwrap();
    assert_eq!(health.failure_streak, 0);
    assert_eq!(health.status, HealthStatus::Healthy);
    assert!(health.open_incidents.is_empty());
    assert_eq!(health.last_success_at, Some(f.now()));
    let all = f.svc.incidents(Some(wf.id), false, 10).await.unwrap();
    assert_eq!(all.len(), 2);
    assert!(all.iter().all(|i| i.resolved_at == Some(f.now())));

    // The same error after the success is a new incident.
    f.exec
        .script("fetch", vec![fail("credentials 'xyz' rejected", false)]);
    run_once(&f, &wf).await;
    assert_eq!(failed_payloads(&mut rx)[0]["incident_new"], true);
}

#[tokio::test]
async fn a_person_acknowledges_an_incident() {
    let f = Fx::new().await;
    let wf = f
        .create(manual("Fetch", vec![echo("fetch", json!({}))]))
        .await;
    let mut rx = f.bus.subscribe();
    f.exec
        .script("fetch", (0..4).map(|_| fail("disk full", false)).collect());
    for _ in 0..3 {
        run_once(&f, &wf).await;
    }
    let incident = f.svc.health(wf.id).await.unwrap().open_incidents[0].clone();
    assert_eq!(incident.occurrences, 3);

    assert!(HumanActor::new("automation").is_err());
    let dana = HumanActor::new("Dana").unwrap();
    let acked = f
        .svc
        .acknowledge_incident(incident.id, &dana)
        .await
        .unwrap();
    assert_eq!(acked.acknowledged_by.as_deref(), Some("Dana"));
    assert_eq!(acked.acknowledged_at, Some(f.now()));
    let health = f.svc.health(wf.id).await.unwrap();
    assert_eq!(
        health.status,
        HealthStatus::Failing,
        "acknowledged: still failing, no longer needs attention"
    );
    let summary = f.svc.health_summary(None).await.unwrap();
    assert_eq!(
        (
            summary.needs_attention,
            summary.failing,
            summary.open_incidents,
            summary.unacknowledged_incidents
        ),
        (0, 1, 1, 0)
    );

    drain(&mut rx);
    run_once(&f, &wf).await;
    let failed = failed_payloads(&mut rx);
    assert_eq!(failed[0]["incident_new"], false);
    assert_eq!(failed[0]["incident_acknowledged"], true);
    let incident = f.svc.health(wf.id).await.unwrap().open_incidents[0].clone();
    assert_eq!(
        (incident.occurrences, incident.occurrences_since_ack),
        (4, 1)
    );

    run_once(&f, &wf).await; // succeeds: resolved
    assert!(matches!(
        f.svc.acknowledge_incident(incident.id, &dana).await,
        Err(AutomationError::Conflict(_))
    ));
    assert!(matches!(
        f.svc.acknowledge_incident(IncidentId::new(), &dana).await,
        Err(AutomationError::NotFound { .. })
    ));
}

#[tokio::test]
async fn the_summary_counts_what_needs_a_look() {
    let f = Fx::new().await;
    let healthy = f
        .create(manual("Healthy", vec![echo("a", json!({}))]))
        .await;
    let failing = f
        .create(manual("Failing", vec![echo("b", json!({}))]))
        .await;
    let mut paused = manual("Paused", vec![echo("c", json!({}))]);
    paused.enabled = false;
    f.create(paused).await;
    f.create(manual("New", vec![echo("d", json!({}))])).await;
    run_once(&f, &healthy).await;
    f.exec.script("b", vec![fail("boom", false)]);
    run_once(&f, &failing).await;

    let summary = f.svc.health_summary(None).await.unwrap();
    let by_name: Vec<(String, HealthStatus)> = summary
        .automations
        .iter()
        .map(|a| (a.workflow_name.clone(), a.status))
        .collect();
    assert_eq!(
        by_name,
        vec![
            ("Failing".to_string(), HealthStatus::Failing),
            ("Healthy".to_string(), HealthStatus::Healthy),
            ("New".to_string(), HealthStatus::New),
            ("Paused".to_string(), HealthStatus::Paused),
        ]
    );
    assert_eq!(
        (
            summary.needs_attention,
            summary.failing,
            summary.paused,
            summary.open_incidents,
            summary.unacknowledged_incidents
        ),
        (0, 1, 1, 1, 1)
    );
    assert!(summary.companies.is_empty());
    let healthy = &summary.automations[1];
    assert_eq!(healthy.model_runs.as_ref().unwrap().today, 1);
    assert_eq!(healthy.model_runs.as_ref().unwrap().limit, Some(48));
    assert!(healthy.check.is_none(), "no pre-check, no check health");
    // The summary serialises for the UI.
    let json = serde_json::to_value(&summary).unwrap();
    assert_eq!(json["automations"][0]["status"], "failing");
}

#[tokio::test]
async fn the_preferred_model_is_stored_and_passed_on() {
    let f = Fx::new().await;
    let mut spec = manual(
        "Pinned",
        vec![echo(
            "work",
            json!({"model": "{{ workflow.preferred_model }}"}),
        )],
    );
    spec.preferred_model = Some("claude-opus-5-5".into());
    let wf = f.create(spec).await;
    run_once(&f, &wf).await;
    assert_eq!(f.exec.calls()[0].params["model"], "claude-opus-5-5");
    assert_eq!(
        f.svc
            .get(wf.id)
            .await
            .unwrap()
            .spec
            .preferred_model
            .as_deref(),
        Some("claude-opus-5-5")
    );
    assert_eq!(
        f.svc
            .health(wf.id)
            .await
            .unwrap()
            .preferred_model
            .as_deref(),
        Some("claude-opus-5-5")
    );
    // Unpinning is a new version; the old version keeps its pin.
    let mut edit = wf.spec.clone();
    edit.preferred_model = None;
    let v2 = f.svc.update(wf.id, edit).await.unwrap();
    assert_eq!(v2.version, 2);
    assert_eq!(
        f.svc
            .get_version(wf.id, 1)
            .await
            .unwrap()
            .spec
            .preferred_model
            .as_deref(),
        Some("claude-opus-5-5")
    );
    // A definition saved before the field existed still loads.
    let mut old = serde_json::to_value(&v2.spec).unwrap();
    let obj = old.as_object_mut().unwrap();
    for k in ["preferred_model", "pre_check", "max_model_runs_per_day"] {
        obj.remove(k);
    }
    let parsed: WorkflowSpec = serde_json::from_value(old).unwrap();
    assert_eq!(parsed.preferred_model, None);
}

#[tokio::test]
async fn imports_and_templates_start_paused() {
    let f = Fx::new().await;
    let mut spec = manual("Shared hook", vec![echo("a", json!({}))]);
    spec.trigger = Trigger::Webhook {
        token: "t".repeat(64),
        secret_ref: Some("hook-secret".into()),
    };
    assert!(spec.enabled);
    let imported = f.svc.import(spec).await.unwrap();
    assert!(
        !imported.spec.enabled,
        "an import never arrives switched on"
    );
    let Trigger::Webhook { token, secret_ref } = &imported.spec.trigger else {
        panic!()
    };
    assert_ne!(token, &"t".repeat(64), "someone else's URL is not reused");
    assert_eq!(secret_ref.as_deref(), Some("hook-secret"));
    assert!(
        aai_automation::templates::all()
            .iter()
            .all(|t| !t.spec.enabled),
        "built-in templates are paused as data, too"
    );
    assert_eq!(
        f.svc.health(imported.id).await.unwrap().status,
        HealthStatus::Paused
    );
}

/// A planted key that the shared redactor recognises (an Anthropic-style
/// key: prefix, version and a long tail). Not a real key.
const PLANTED_KEY: &str = "sk-ant-api03-PLANTEDtestKEYnotREAL0123456789abcdef";

#[tokio::test]
async fn errors_are_redacted_when_stored_and_when_read_back() {
    let f = Fx::new().await;
    let wf = f
        .create(manual("Fetch", vec![echo("fetch", json!({}))]))
        .await;
    f.exec.script(
        "fetch",
        vec![fail(
            &format!("provider said: invalid x-api-key {PLANTED_KEY} (401)"),
            false,
        )],
    );
    run_once(&f, &wf).await;

    // Shown redacted, on the card and in the incident.
    let health = f.svc.health(wf.id).await.unwrap();
    let shown = health.last_error.clone().unwrap();
    assert!(!shown.contains("PLANTED"), "{shown}");
    assert!(shown.contains("[redacted]"), "{shown}");
    let incident = &health.open_incidents[0];
    assert!(
        !incident.last_error.contains("PLANTED"),
        "{}",
        incident.last_error
    );
    assert!(
        !incident.signature.contains("PLANTED"),
        "{}",
        incident.signature
    );
    let summary = serde_json::to_string(&f.svc.health_summary(None).await.unwrap()).unwrap();
    assert!(!summary.contains("PLANTED"), "{summary}");

    // Never stored in the clear.
    let stored: Vec<(Option<String>,)> =
        sqlx::query_as("SELECT last_error FROM automation_health UNION ALL SELECT last_error FROM automation_incidents")
            .fetch_all(f.db.pool())
            .await
            .unwrap();
    assert!(!stored.is_empty());
    assert!(
        stored
            .iter()
            .all(|(e,)| !e.as_deref().unwrap_or("").contains("PLANTED"))
    );

    // A row written before errors were redacted is redacted when read.
    sqlx::query("UPDATE automation_health SET last_error = ?")
        .bind(format!("old error with {PLANTED_KEY}"))
        .execute(f.db.pool())
        .await
        .unwrap();
    sqlx::query("UPDATE automation_incidents SET last_error = ?, signature = ?")
        .bind(format!("old error with {PLANTED_KEY}"))
        .bind(format!("old error with {PLANTED_KEY}"))
        .execute(f.db.pool())
        .await
        .unwrap();
    let health = f.svc.health(wf.id).await.unwrap();
    assert!(!health.last_error.unwrap().contains("PLANTED"));
    assert!(!health.open_incidents[0].last_error.contains("PLANTED"));
    assert!(!health.open_incidents[0].signature.contains("PLANTED"));
    let summary = serde_json::to_string(&f.svc.health_summary(None).await.unwrap()).unwrap();
    assert!(!summary.contains("PLANTED"), "{summary}");
}

#[tokio::test]
async fn a_failed_steps_error_is_redacted_in_run_history_and_the_event() {
    let f = Fx::new().await;
    let wf = f
        .create(manual("Fetch", vec![echo("fetch", json!({}))]))
        .await;
    let mut rx = f.bus.subscribe();
    // A retryable failure first (kept on the step while it waits), then the
    // final one.
    f.exec.script(
        "fetch",
        vec![
            fail(&format!("401: key {PLANTED_KEY} was refused"), true),
            fail(&format!("401: key {PLANTED_KEY} was refused"), false),
        ],
    );
    let run = run_once(&f, &wf).await;
    for _ in 0..5 {
        if f.status(run).await == RunStatus::Failed {
            break;
        }
        f.advance(Duration::hours(1));
        f.tick().await;
    }
    assert_eq!(f.status(run).await, RunStatus::Failed);

    // Run history: the run and its step record.
    let detail = f.svc.get_run(run).await.unwrap();
    let error = detail.run.error.clone().unwrap();
    assert!(!error.contains("PLANTED"), "{error}");
    assert!(error.contains("[redacted]"), "{error}");
    for step in &detail.steps {
        let e = step.error.as_deref().unwrap_or("");
        assert!(!e.contains("PLANTED"), "{e}");
    }
    let page = f
        .svc
        .list_runs(&RunFilter {
            workflow: Some(wf.id),
            ..Default::default()
        })
        .await
        .unwrap();
    assert!(
        !serde_json::to_string(&page.items)
            .unwrap()
            .contains("PLANTED")
    );

    // The WorkflowFailed event: payload and summary, as they are saved.
    let failed: Vec<Event> = drain(&mut rx)
        .into_iter()
        .filter(|e| e.kind == EventKind::WorkflowFailed)
        .collect();
    assert_eq!(failed.len(), 1);
    assert!(
        !failed[0].summary.contains("PLANTED"),
        "{}",
        failed[0].summary
    );
    assert!(
        failed[0].summary.contains("[redacted]"),
        "{}",
        failed[0].summary
    );
    assert!(!failed[0].payload.to_string().contains("PLANTED"));

    // Never stored in the clear.
    let raw: Vec<(Option<String>,)> = sqlx::query_as(
        "SELECT error FROM automation_runs UNION ALL SELECT error FROM automation_step_runs",
    )
    .fetch_all(f.db.pool())
    .await
    .unwrap();
    assert!(
        raw.iter()
            .all(|(e,)| !e.as_deref().unwrap_or("").contains("PLANTED"))
    );
}
