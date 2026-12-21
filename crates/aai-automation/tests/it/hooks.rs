//! Owner event hooks: owner events start hooks, and automations starting
//! automations are protected against loops.

use super::*;
use aai_automation::hooks::{HookAction, HookSpec, MAX_HOOK_CHAIN, OwnerEvent, hook_action_specs};

async fn fx() -> Fx {
    fx_with(EngineConfig::default()).await
}

async fn fx_with(config: EngineConfig) -> Fx {
    let mut parts = Parts::new();
    parts.config = config;
    parts
        .catalog
        .register(ActionSpec::new("notify.owner", "Notify").idempotent(true));
    for spec in hook_action_specs() {
        parts.catalog.register(spec);
    }
    Fx::with(parts).await
}

/// The context of step `act` in a run of `wf`, as the executor would see it.
fn ctx_of(wf: &Workflow, run: WorkflowRunId, payload: Value) -> RunContext {
    RunContext {
        run_id: run,
        workflow_id: wf.id,
        workflow_version: wf.version,
        workflow_name: wf.spec.name.clone(),
        company: wf.spec.company,
        step_id: "act".into(),
        attempt: 1,
        idempotency_key: format!("{run}:act:1"),
        resumed_after_interruption: false,
        trigger: TriggerInfo {
            kind: TriggerKind::Event,
            payload,
            event: Some(json!({"id": "e1", "topic": "task.done", "summary": "Task done"})),
            actor: None,
        },
        unprompted: true,
        approval: None,
        check: None,
    }
}

async fn enabled(f: &Fx, spec: WorkflowSpec) -> Workflow {
    let wf = f.create(spec).await;
    f.svc.enable(wf.id).await.unwrap();
    f.svc.get(wf.id).await.unwrap()
}

fn notify_hook(event: OwnerEvent, per_hour: Option<u32>) -> WorkflowSpec {
    HookSpec {
        name: "Tell me".into(),
        company: None,
        event,
        action: HookAction::Notify {
            title: "{{ trigger.event.summary }}".into(),
            body: None,
        },
        max_runs_per_hour: per_hour,
    }
    .to_workflow()
    .unwrap()
}

#[tokio::test]
async fn owner_events_start_hooks_and_the_rate_cap_holds() {
    let f = fx().await;
    let done = enabled(&f, notify_hook(OwnerEvent::TaskDone, Some(1))).await;
    let pr = enabled(&f, notify_hook(OwnerEvent::PrOpened, None)).await;

    let busy = f
        .svc
        .on_event(&f.event(EventKind::TaskStatusChanged, json!({"to": "in_progress"})))
        .await
        .unwrap();
    assert!(busy.started.is_empty());
    let first = f
        .svc
        .on_event(&f.event(EventKind::TaskStatusChanged, json!({"to": "completed"})))
        .await
        .unwrap();
    assert_eq!(
        first.started.iter().map(|(w, _)| *w).collect::<Vec<_>>(),
        [done.id]
    );
    let second = f
        .svc
        .on_event(&f.event(EventKind::TaskStatusChanged, json!({"to": "completed"})))
        .await
        .unwrap();
    assert!(matches!(
        second.skipped.as_slice(),
        [(w, SkipReason::RateLimited { .. })] if *w == done.id
    ));

    let opened = f
        .svc
        .on_signal(&Signal::new("pr.opened", json!({"pr_id": "42"})))
        .await
        .unwrap();
    assert_eq!(
        opened.started.iter().map(|(w, _)| *w).collect::<Vec<_>>(),
        [pr.id]
    );
    f.tick().await;
    let calls = f.exec.calls();
    assert_eq!(calls.len(), 2);
    assert!(calls.iter().all(|c| c.kind == "notify.owner"));
}

#[tokio::test]
async fn an_automation_starts_another_once_with_the_chain_recorded() {
    let f = fx().await;
    let a = enabled(&f, manual("A", vec![echo("act", json!({}))])).await;
    let b = enabled(&f, manual("B", vec![echo("act", json!({}))])).await;
    let run = WorkflowRunId::new();
    let ctx = ctx_of(&a, run, json!({}));
    let started = f.svc.trigger_from_automation(b.id, &ctx).await.unwrap();
    let run_b = started.run().expect("B started").clone();
    assert_eq!(run_b.trigger.kind, TriggerKind::Event);
    assert_eq!(
        run_b.trigger.actor.as_deref(),
        Some(format!("automation:{}", a.id).as_str())
    );
    assert_eq!(
        aai_automation::hooks::hook_chain(&run_b.trigger.payload),
        vec![a.id]
    );
    assert_eq!(run_b.trigger.payload["origin_event"]["topic"], "task.done");
    // The same step retried or resumed does not start B twice.
    let again = f.svc.trigger_from_automation(b.id, &ctx).await.unwrap();
    assert_eq!(again, TriggerOutcome::Skipped(SkipReason::Duplicate));
}

#[tokio::test]
async fn loops_and_long_chains_are_refused() {
    let f = fx().await;
    let a = enabled(&f, manual("A", vec![echo("act", json!({}))])).await;
    let b = enabled(&f, manual("B", vec![echo("act", json!({}))])).await;
    let c = enabled(&f, manual("C", vec![echo("act", json!({}))])).await;
    let d = enabled(&f, manual("D", vec![echo("act", json!({}))])).await;
    let is_loop =
        |o: &TriggerOutcome| matches!(o, TriggerOutcome::Skipped(SkipReason::HookLoop { .. }));

    // A never starts itself.
    let own = ctx_of(&a, WorkflowRunId::new(), json!({}));
    assert!(is_loop(
        &f.svc.trigger_from_automation(a.id, &own).await.unwrap()
    ));
    // B, started by A, may not start A again.
    let b_ctx = ctx_of(
        &b,
        WorkflowRunId::new(),
        json!({"hook_chain": [a.id.to_string()]}),
    );
    assert!(is_loop(
        &f.svc.trigger_from_automation(a.id, &b_ctx).await.unwrap()
    ));
    // A -> B -> C is the longest chain: C may not start D.
    assert_eq!(MAX_HOOK_CHAIN, 3);
    let c_ctx = ctx_of(
        &c,
        WorkflowRunId::new(),
        json!({"hook_chain": [a.id.to_string(), b.id.to_string()]}),
    );
    assert!(is_loop(
        &f.svc.trigger_from_automation(d.id, &c_ctx).await.unwrap()
    ));
    // But B may start C.
    let ok = f.svc.trigger_from_automation(c.id, &b_ctx).await.unwrap();
    assert!(ok.run().is_some());
    assert!(f.runs_of(&a).await.is_empty() && f.runs_of(&d).await.is_empty());
}

#[tokio::test]
async fn a_disabled_target_or_the_emergency_stop_starts_nothing() {
    let f = fx().await;
    let a = enabled(&f, manual("A", vec![echo("act", json!({}))])).await;
    let off = f.create(manual("Off", vec![echo("act", json!({}))])).await;
    f.svc.disable(off.id).await.unwrap();
    let ctx = ctx_of(&a, WorkflowRunId::new(), json!({}));
    assert_eq!(
        f.svc.trigger_from_automation(off.id, &ctx).await.unwrap(),
        TriggerOutcome::Skipped(SkipReason::Disabled)
    );
    let b = enabled(&f, manual("B", vec![echo("act", json!({}))])).await;
    f.estop.store(true, Ordering::SeqCst);
    assert_eq!(
        f.svc.trigger_from_automation(b.id, &ctx).await.unwrap(),
        TriggerOutcome::Skipped(SkipReason::EmergencyStop)
    );
}

#[tokio::test]
async fn the_webhook_step_passes_the_engine_approval_policy() {
    // An owner who wants every change approved gets the webhook held too.
    let f = fx_with(EngineConfig {
        approval_policy: aai_core::ApprovalPolicy::AlwaysAsk,
        ..EngineConfig::default()
    })
    .await;
    let spec = HookSpec {
        name: "Ping".into(),
        company: None,
        event: OwnerEvent::CiFailed,
        action: HookAction::PostWebhook {
            url: "https://hooks.example.test/ci".into(),
            secret_ref: None,
        },
        max_runs_per_hour: None,
    }
    .to_workflow()
    .unwrap();
    let wf = enabled(&f, spec).await;
    let d = f
        .svc
        .on_signal(&Signal::new("ci.failed", json!({})))
        .await
        .unwrap();
    let (_, run) = d.started[0];
    f.tick().await;
    assert_eq!(f.status(run).await, RunStatus::WaitingApproval);
    assert!(
        f.exec.calls().is_empty(),
        "nothing is posted before approval"
    );
    assert_eq!(f.runs_of(&wf).await.len(), 1);
}
