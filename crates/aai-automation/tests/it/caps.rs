//! Daily caps on model runs, per automation and per company: a trigger over
//! the cap is held with a visible reason, never dropped silently.

use super::*;
use aai_core::id::CompanyId;

fn on_topic(name: &str, topic: &str) -> WorkflowSpec {
    let mut spec = manual(name, vec![echo("work", json!({"i": "{{ payload.i? }}"}))]);
    spec.trigger = Trigger::Event {
        kinds: vec![],
        topics: vec![topic.to_string()],
        filter: Condition::always(),
    };
    spec
}

async fn signal(f: &Fx, topic: &str) -> EventDispatch {
    f.svc
        .on_signal(&Signal::new(topic, json!({})))
        .await
        .unwrap()
}

async fn company(f: &Fx) -> CompanyId {
    let id = CompanyId::new();
    sqlx::query(
        "INSERT INTO companies (id, name, created_at, updated_at) VALUES (?, 'Studio', ?, ?)",
    )
    .bind(id.to_string())
    .bind(aai_storage::ts(f.now()))
    .bind(aai_storage::ts(f.now()))
    .execute(f.db.pool())
    .await
    .unwrap();
    id
}

#[tokio::test]
async fn a_daily_cap_holds_unattended_runs_until_the_next_day() {
    let f = Fx::new().await; // Thursday 10:00 UTC
    let mut spec = on_topic("Digest", "news");
    spec.max_model_runs_per_day = Some(2);
    let wf = f.create(spec).await;
    for _ in 0..2 {
        assert_eq!(signal(&f, "news").await.started.len(), 1);
        f.tick().await;
    }
    let held = signal(&f, "news").await;
    assert!(held.started.is_empty() && held.skipped.is_empty());
    assert_eq!(held.held.len(), 1);
    let reason = &held.held[0].1;
    assert!(
        reason.contains("daily limit of 2 model runs for this automation is reached (2 today)"),
        "{reason}"
    );
    assert!(reason.contains("2026-12-18T00:00:00+00:00"), "{reason}");

    let health = f.svc.health(wf.id).await.unwrap();
    assert_eq!(health.last_skip_reason.as_deref(), Some(reason.as_str()));
    assert_eq!(health.last_skip_at, Some(f.now()));
    let usage = health.model_runs.unwrap();
    assert_eq!((usage.today, usage.limit), (2, Some(2)));
    assert_eq!(usage.resets_at, utc("2026-12-18T00:00:00Z"));
    assert_eq!(
        health.status,
        HealthStatus::Healthy,
        "a hold is not a failure"
    );

    // A person can still run it; the run is counted.
    let run = f.start(&wf, json!({})).await;
    f.tick().await;
    assert_eq!(f.status(run).await, RunStatus::Succeeded);
    let usage = f.svc.health(wf.id).await.unwrap().model_runs.unwrap();
    assert_eq!(usage.today, 3);

    // A new day.
    f.clock.set(utc("2026-12-18T00:00:01Z"));
    assert_eq!(signal(&f, "news").await.started.len(), 1);
}

#[tokio::test]
async fn runs_admitted_together_cannot_both_take_the_last_slot() {
    let f = Fx::new().await;
    let mut spec = on_topic("Digest", "news");
    spec.max_model_runs_per_day = Some(1);
    let wf = f.create(spec).await;
    // Both are admitted before either has started its steps.
    let a = signal(&f, "news").await.started[0].1;
    let b = signal(&f, "news").await.started[0].1;
    f.tick().await;
    assert_eq!(f.exec.count(), 1);
    let (ran, refused) = if f.status(a).await == RunStatus::Succeeded {
        (a, b)
    } else {
        (b, a)
    };
    assert_eq!(f.status(ran).await, RunStatus::Succeeded);
    let refused = f.run(refused).await;
    assert_eq!(refused.status, RunStatus::Cancelled);
    assert!(
        refused
            .error
            .as_deref()
            .unwrap()
            .contains("daily limit of 1 model runs"),
        "the reason is on the run: {:?}",
        refused.error
    );
    let health = f.svc.health(wf.id).await.unwrap();
    assert_eq!(health.failure_streak, 0);
    assert!(health.last_skip_reason.is_some());
}

#[tokio::test]
async fn a_company_cap_spans_its_automations() {
    let f = Fx::new().await;
    let c = company(&f).await;
    let mut first = on_topic("First", "a");
    first.company = Some(c);
    let mut second = on_topic("Second", "b");
    second.company = Some(c);
    f.create(first).await;
    let second = f.create(second).await;

    let usage = f.svc.set_company_model_cap(c, Some(Some(1))).await.unwrap();
    assert_eq!((usage.today, usage.limit), (0, Some(1)));
    assert_eq!(signal(&f, "a").await.started.len(), 1);
    f.tick().await;
    let held = signal(&f, "b").await;
    assert_eq!(held.held.len(), 1);
    assert_eq!(held.held[0].0, second.id);
    assert!(
        held.held[0].1.contains("for its company"),
        "{}",
        held.held[0].1
    );

    let summary = f.svc.health_summary(Some(c)).await.unwrap();
    assert_eq!(summary.automations.len(), 2);
    assert_eq!(summary.companies.len(), 1);
    assert_eq!(summary.companies[0].company, c);
    assert_eq!(summary.companies[0].usage.today, 1);

    // Explicitly unlimited, then back to the engine default (none).
    f.svc.set_company_model_cap(c, Some(None)).await.unwrap();
    assert_eq!(signal(&f, "b").await.started.len(), 1);
    let usage = f.svc.set_company_model_cap(c, None).await.unwrap();
    assert_eq!(usage.limit, None);
}

#[tokio::test]
async fn the_company_default_applies_without_a_company_setting() {
    let f = Fx::with_config(|c| c.default_company_max_model_runs_per_day = Some(1)).await;
    let c = company(&f).await;
    let mut spec = on_topic("Only", "a");
    spec.company = Some(c);
    f.create(spec).await;
    assert_eq!(signal(&f, "a").await.started.len(), 1);
    f.tick().await;
    assert_eq!(signal(&f, "a").await.held.len(), 1);
    assert_eq!(f.svc.company_model_runs(c).await.unwrap().limit, Some(1));
}

#[tokio::test]
async fn model_free_automations_are_not_capped() {
    let parts = Parts::new();
    parts
        .catalog
        .register(ActionSpec::new("test.notify", "Send a notification").uses_model(false));
    let f = Fx::with(parts).await;
    let mut spec = on_topic("Ping", "ping");
    spec.steps = vec![Step::action("ping", "test.notify", json!({}))];
    spec.entry = "ping".into();
    spec.max_model_runs_per_day = Some(1);
    let wf = f.create(spec).await;
    for _ in 0..3 {
        assert_eq!(signal(&f, "ping").await.started.len(), 1);
        f.tick().await;
    }
    assert_eq!(f.exec.count(), 3);
    assert!(f.svc.health(wf.id).await.unwrap().model_runs.is_none());
}

#[tokio::test]
async fn a_webhook_over_its_cap_is_held_with_429() {
    let f = Fx::new().await;
    let mut spec = manual("Hook", vec![echo("react", json!({}))]);
    spec.trigger = Trigger::Webhook {
        token: String::new(),
        secret_ref: None,
    };
    spec.max_model_runs_per_day = Some(1);
    let wf = f.create(spec).await;
    let Trigger::Webhook { token, .. } = wf.spec.trigger.clone() else {
        panic!()
    };
    let first = f.svc.handle_webhook(&token, &[], b"{}").await.unwrap();
    assert_eq!(first.http_status(), 202);
    f.tick().await;
    let second = f.svc.handle_webhook(&token, &[], b"{}").await.unwrap();
    assert_eq!(second.http_status(), 429);
    assert!(matches!(second, WebhookResult::Held { workflow_id, .. } if workflow_id == wf.id));
}

#[tokio::test]
async fn the_counting_day_follows_the_configured_zone() {
    let f = Fx::with_config(|c| c.day_zone = "America/New_York".parse::<Tz>().unwrap()).await;
    let mut spec = on_topic("Digest", "news");
    spec.max_model_runs_per_day = Some(1);
    let wf = f.create(spec).await;
    // 10:00 UTC is 05:00 in New York; the day ends at 05:00 UTC tomorrow.
    assert_eq!(signal(&f, "news").await.started.len(), 1);
    f.tick().await;
    let usage = f.svc.health(wf.id).await.unwrap().model_runs.unwrap();
    assert_eq!(usage.resets_at, utc("2026-12-18T05:00:00Z"));
    f.clock.set(utc("2026-12-18T04:59:59Z"));
    assert_eq!(signal(&f, "news").await.held.len(), 1);
    f.clock.set(utc("2026-12-18T05:00:00Z"));
    assert_eq!(signal(&f, "news").await.started.len(), 1);
}
