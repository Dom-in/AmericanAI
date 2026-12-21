//! Pre-checks that misbehave: panics, hangs, and failures on event triggers.
//! Each is a visible failure with backoff, never "nothing new" and never a loop.

use super::prechecks::{ScriptedProbe, with_probe};
use super::*;
use aai_automation::precheck::PRE_CHECK_STEP;

struct Faulty {
    hang: bool,
}

#[async_trait]
impl CheckProbe for Faulty {
    async fn probe(
        &self,
        _kind: &str,
        _params: &Value,
        _cursor: Option<&Value>,
        _ctx: &ProbeContext,
    ) -> Result<ProbeFindings, String> {
        if self.hang {
            std::future::pending::<()>().await;
        }
        panic!("probe bug")
    }
}

fn service(f: &Fx, probe: Arc<dyn CheckProbe>) -> AutomationService {
    AutomationService::builder(f.db.clone(), f.bus.clone(), f.exec.clone())
        .catalog(f.catalog.clone())
        .clock(Arc::new(f.clock.clone()))
        .config(f.config.clone())
        .probe(probe)
        .build()
}

fn on_topic(check: PreCheck) -> WorkflowSpec {
    let mut spec = manual("Watcher", vec![echo("work", json!({}))]);
    spec.trigger = Trigger::Event {
        kinds: vec![],
        topics: vec!["poke".into()],
        filter: Condition::always(),
    };
    spec.pre_check = Some(check);
    spec
}

fn probe_check() -> PreCheck {
    PreCheck::Probe {
        kind: "api.new".into(),
        params: json!({}),
    }
}

async fn poke(f: &Fx) -> EventDispatch {
    f.svc
        .on_signal(&Signal::new("poke", json!({})))
        .await
        .unwrap()
}

#[tokio::test]
async fn a_panicking_probe_fails_the_check_not_the_engine() {
    let mut f = Fx::new().await;
    f.svc = service(&f, Arc::new(Faulty { hang: false }));
    f.create(on_topic(probe_check())).await;
    let run = poke(&f).await.started[0].1;
    f.tick().await;
    let run = f.run(run).await;
    assert_eq!(run.status, RunStatus::Failed);
    assert_eq!(
        run.error.as_deref(),
        Some("pre-check failed: the pre-check panicked")
    );
    assert_eq!(f.exec.count(), 0);
}

#[tokio::test]
async fn a_hanging_probe_times_out_as_a_failure() {
    let mut f =
        Fx::with_config(|c| c.pre_check_timeout = std::time::Duration::from_millis(50)).await;
    f.svc = service(&f, Arc::new(Faulty { hang: true }));
    let wf = f.create(on_topic(probe_check())).await;
    let run = poke(&f).await.started[0].1;
    f.tick().await;
    let run = f.run(run).await;
    assert_eq!(run.status, RunStatus::Failed);
    assert!(run.error.unwrap().contains("timed out after 0.05 s"));
    let step = f.step(run.id, PRE_CHECK_STEP).await;
    assert_eq!(step.status, StepStatus::Failed);
    assert_eq!(step.attempts, 1);
    assert!(
        step.input.unwrap()["label"]
            .as_str()
            .unwrap()
            .contains("api.new")
    );
    assert_eq!(f.svc.health(wf.id).await.unwrap().failure_streak, 1);
}

#[tokio::test]
async fn events_are_held_while_the_check_backs_off_and_resume_after() {
    let mut f = Fx::new().await;
    let probe = Arc::new(ScriptedProbe::default());
    with_probe(&mut f, probe.clone());
    let wf = f.create(on_topic(probe_check())).await;

    probe.answer(Err("HTTP 500".into()));
    poke(&f).await;
    f.tick().await;
    // Inside the 15-minute backoff: held, no run, no probe call.
    f.advance(Duration::minutes(5));
    let held = poke(&f).await;
    assert!(held.started.is_empty());
    assert_eq!(held.held.len(), 1);
    assert_eq!(held.held[0].0, wf.id);
    assert_eq!(f.runs_of(&wf).await.len(), 1);
    assert_eq!(probe.cursors().len(), 1);
    // A person can still run it (and the check is skipped for them).
    let manual_run = f.start(&wf, json!({})).await;
    f.tick().await;
    assert_eq!(f.status(manual_run).await, RunStatus::Succeeded);
    // After the backoff the next event is checked again.
    f.advance(Duration::minutes(11));
    probe.answer(Ok(ProbeFindings {
        items: vec![json!(1)],
        cursor: None,
        first_look: false,
    }));
    let started = poke(&f).await.started[0].1;
    f.tick().await;
    assert_eq!(f.status(started).await, RunStatus::Succeeded);
    assert_eq!(probe.cursors().len(), 2);
}

#[tokio::test]
async fn the_emergency_stop_still_wins_over_holds() {
    let mut f = Fx::new().await;
    let probe = Arc::new(ScriptedProbe::default());
    with_probe(&mut f, probe.clone());
    let wf = f.create(on_topic(probe_check())).await;
    probe.answer(Err("HTTP 500".into()));
    poke(&f).await;
    f.tick().await;
    f.estop.store(true, std::sync::atomic::Ordering::SeqCst);
    let d = poke(&f).await;
    assert!(d.held.is_empty());
    assert_eq!(d.skipped, vec![(wf.id, SkipReason::EmergencyStop)]);
}
