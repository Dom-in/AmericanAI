//! Cheap pre-checks: only a check that finds something lets the steps run;
//! a failed check is a failure with backoff, never "nothing new"; the cursor
//! moves only when a run succeeds.

use super::*;
use aai_automation::precheck::PRE_CHECK_STEP;

/// Answers from a script; records the cursor it was given each time.
#[derive(Default)]
pub struct ScriptedProbe {
    answers: Mutex<VecDeque<Result<ProbeFindings, String>>>,
    pub seen: Mutex<Vec<(String, Option<Value>)>>,
}

impl ScriptedProbe {
    pub fn answer(&self, a: Result<ProbeFindings, String>) {
        self.answers.lock().unwrap().push_back(a);
    }

    pub fn cursors(&self) -> Vec<Option<Value>> {
        self.seen
            .lock()
            .unwrap()
            .iter()
            .map(|(_, c)| c.clone())
            .collect()
    }
}

#[async_trait]
impl CheckProbe for ScriptedProbe {
    async fn probe(
        &self,
        kind: &str,
        _params: &Value,
        cursor: Option<&Value>,
        _ctx: &ProbeContext,
    ) -> Result<ProbeFindings, String> {
        self.seen
            .lock()
            .unwrap()
            .push((kind.to_string(), cursor.cloned()));
        self.answers
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or_else(|| Ok(ProbeFindings::default()))
    }
}

pub fn items(n: usize, cursor: &str) -> Result<ProbeFindings, String> {
    Ok(ProbeFindings {
        items: (0..n).map(|i| json!({"n": i})).collect(),
        cursor: Some(json!(cursor)),
        first_look: false,
    })
}

/// A service over the fixture's database with `probe` installed.
pub fn with_probe(f: &mut Fx, probe: Arc<ScriptedProbe>) {
    f.svc = AutomationService::builder(f.db.clone(), f.bus.clone(), f.exec.clone())
        .catalog(f.catalog.clone())
        .secrets(f.secrets.clone())
        .clock(Arc::new(f.clock.clone()))
        .emergency_stop(f.estop.clone())
        .config(f.config.clone())
        .probe(probe)
        .build();
}

fn hourly(name: &str, check: PreCheck) -> WorkflowSpec {
    let mut spec = manual(
        name,
        vec![echo(
            "summarise",
            json!({"found": "{{ check.items? }}", "summary": "{{ check.summary? }}"}),
        )],
    );
    spec.trigger = Trigger::Schedule {
        schedule: Schedule::cron("0 * * * *"),
    };
    spec.pre_check = Some(check);
    spec
}

fn feed() -> PreCheck {
    PreCheck::Probe {
        kind: "feed.new_items".into(),
        params: json!({"url": "https://example.com/feed"}),
    }
}

/// Move to the next full hour and tick; return the run the schedule fired, if any.
async fn next_hour(f: &Fx) -> (TickReport, Option<WorkflowRunId>) {
    f.advance(Duration::hours(1));
    let report = f.tick().await;
    let run = report.fired.first().map(|(_, r)| *r);
    (report, run)
}

#[tokio::test]
async fn only_a_check_that_finds_something_wakes_the_steps_and_the_cursor_follows_success() {
    let mut f = Fx::new().await; // 10:00
    let probe = Arc::new(ScriptedProbe::default());
    with_probe(&mut f, probe.clone());
    let wf = f.create(hourly("Feed digest", feed())).await;

    // 11:00 — two new items: the steps run and see them.
    probe.answer(items(2, "c1"));
    let (_, run) = next_hour(&f).await;
    let run = run.expect("fired");
    assert_eq!(f.status(run).await, RunStatus::Succeeded);
    let call = &f.exec.calls()[0];
    assert_eq!(call.params["found"], json!([{"n": 0}, {"n": 1}]));
    assert_eq!(call.params["summary"], "2 new item(s) from feed.new_items");
    let check = f.step(run, PRE_CHECK_STEP).await;
    assert_eq!(check.status, StepStatus::Succeeded);
    assert_eq!(check.output.as_ref().unwrap()["found"], true);

    // 12:00 — nothing new: the run ends quietly and no step runs.
    probe.answer(items(0, "c1"));
    let (_, run) = next_hour(&f).await;
    let run = run.unwrap();
    assert_eq!(f.status(run).await, RunStatus::SucceededSilently);
    assert_eq!(f.exec.count(), 1, "no model work when nothing is new");

    // 13:00 — new items, but the steps fail: the cursor must not move.
    probe.answer(items(1, "c2"));
    f.exec
        .script("summarise", vec![fail("model refused", false)]);
    let (_, run) = next_hour(&f).await;
    assert_eq!(f.status(run.unwrap()).await, RunStatus::Failed);

    // 14:00 — offered again from the last committed cursor.
    probe.answer(items(1, "c2"));
    let (_, run) = next_hour(&f).await;
    assert_eq!(f.status(run.unwrap()).await, RunStatus::Succeeded);
    // 15:00
    next_hour(&f).await;
    assert_eq!(
        probe.cursors(),
        vec![
            None,
            Some(json!("c1")),
            Some(json!("c1")),
            Some(json!("c1")),
            Some(json!("c2")),
        ],
        "the cursor moves only after a successful run"
    );
    let health = f.svc.health(wf.id).await.unwrap();
    assert_eq!(
        health.check.unwrap().last_outcome,
        Some(CheckOutcome::NothingNew)
    );
}

#[tokio::test]
async fn a_failed_check_fails_visibly_backs_off_and_is_never_nothing_new() {
    let mut f = Fx::new().await;
    let probe = Arc::new(ScriptedProbe::default());
    with_probe(&mut f, probe.clone());
    let wf = f.create(hourly("Feed digest", feed())).await;
    let mut rx = f.bus.subscribe();

    // 11:00 — the feed is unreachable.
    probe.answer(Err("feed unreachable: connection refused".into()));
    let (_, run) = next_hour(&f).await;
    let run = f.run(run.unwrap()).await;
    assert_eq!(run.status, RunStatus::Failed);
    assert_eq!(
        run.error.as_deref(),
        Some("pre-check failed: feed unreachable: connection refused")
    );
    assert_eq!(run.failed_step.as_deref(), Some(PRE_CHECK_STEP));
    assert_eq!(f.exec.count(), 0);
    let failed = drain(&mut rx)
        .into_iter()
        .find(|e| e.kind == EventKind::WorkflowFailed)
        .expect("a failure event");
    assert_eq!(failed.payload["failure_streak"], 1);
    assert_eq!(failed.payload["incident_new"], true);

    let health = f.svc.health(wf.id).await.unwrap();
    let check = health.check.clone().unwrap();
    assert_eq!(check.last_outcome, Some(CheckOutcome::Failed));
    assert_eq!(check.consecutive_failures, 1);
    assert_eq!(check.backoff_until, Some(f.now() + Duration::minutes(15)));
    assert_eq!(health.status, HealthStatus::Failing);
    assert_eq!(health.open_incidents.len(), 1);

    // 12:00 is after the 15-minute backoff: checked again, fails again (30 min).
    probe.answer(Err("feed unreachable: connection refused".into()));
    let (_, run) = next_hour(&f).await;
    assert_eq!(f.status(run.unwrap()).await, RunStatus::Failed);
    let check = f.svc.health(wf.id).await.unwrap().check.unwrap();
    assert_eq!(check.consecutive_failures, 2);
    assert_eq!(check.backoff_until, Some(f.now() + Duration::minutes(30)));

    // 13:00 and 14:00: the backoff doubles to 1 h and 2 h.
    for minutes in [60, 120] {
        probe.answer(Err("feed unreachable: connection refused".into()));
        let (_, run) = next_hour(&f).await;
        assert_eq!(f.status(run.unwrap()).await, RunStatus::Failed);
        let check = f.svc.health(wf.id).await.unwrap().check.unwrap();
        assert_eq!(
            check.backoff_until,
            Some(f.now() + Duration::minutes(minutes))
        );
    }
    // 14:00 failed with a 2 h backoff: 15:00 is held without a run.
    let (report, run) = next_hour(&f).await;
    assert!(run.is_none());
    assert_eq!(report.held.len(), 1);
    assert!(report.held[0].1.contains("pre-check failed 4 time(s)"));
    let health = f.svc.health(wf.id).await.unwrap();
    assert_eq!(health.last_skip_at, Some(f.now()));
    assert!(health.last_skip_reason.unwrap().contains("pre-check"));
    assert_eq!(health.status, HealthStatus::NeedsAttention);
    assert_eq!(health.open_incidents.len(), 1, "one incident, not four");
    assert_eq!(health.open_incidents[0].occurrences, 4);
    assert_eq!(probe.cursors().len(), 4, "a held trigger does not probe");

    // 16:00 — the backoff is over; the feed answers again and all is well.
    probe.answer(items(1, "c1"));
    let (_, run) = next_hour(&f).await;
    assert_eq!(f.status(run.unwrap()).await, RunStatus::Succeeded);
    let health = f.svc.health(wf.id).await.unwrap();
    assert_eq!(health.status, HealthStatus::Healthy);
    assert!(health.open_incidents.is_empty());
    let check = health.check.unwrap();
    assert_eq!(check.consecutive_failures, 0);
    assert_eq!(check.backoff_until, None);
}

#[tokio::test]
async fn without_a_probe_the_check_fails_instead_of_finding_nothing() {
    let f = Fx::new().await;
    f.create(hourly("Feed digest", feed())).await;
    let (_, run) = next_hour(&f).await;
    let run = f.run(run.unwrap()).await;
    assert_eq!(run.status, RunStatus::Failed);
    assert_eq!(
        run.error.as_deref(),
        Some("pre-check failed: no check probe is installed for 'feed.new_items'")
    );
}

#[tokio::test]
async fn a_person_running_it_by_hand_skips_the_check() {
    let mut f = Fx::new().await;
    let probe = Arc::new(ScriptedProbe::default());
    with_probe(&mut f, probe.clone());
    let wf = f.create(hourly("Feed digest", feed())).await;
    let run = f.start(&wf, json!({})).await;
    f.tick().await;
    assert_eq!(f.status(run).await, RunStatus::Succeeded);
    assert_eq!(f.exec.count(), 1);
    assert!(probe.cursors().is_empty(), "no probe for a manual run");
    assert_eq!(f.exec.calls()[0].params["found"], Value::Null);
}

#[tokio::test]
async fn a_payload_check_decides_before_any_step() {
    let f = Fx::new().await;
    let mut spec = manual(
        "Issues",
        vec![echo(
            "triage",
            json!({"title": "{{ check.items[0].issue.title }}"}),
        )],
    );
    spec.trigger = Trigger::Event {
        kinds: vec![],
        topics: vec!["github.issue".into()],
        filter: Condition::always(),
    };
    spec.pre_check = Some(PreCheck::PayloadMatches {
        condition: r#"payload.action == "opened""#.into(),
    });
    let wf = f.create(spec).await;

    let closed = Signal::new(
        "github.issue",
        json!({"action": "closed", "issue": {"title": "A"}}),
    );
    let opened = Signal::new(
        "github.issue",
        json!({"action": "opened", "issue": {"title": "B"}}),
    );
    let first = f.svc.on_signal(&closed).await.unwrap().started[0].1;
    let second = f.svc.on_signal(&opened).await.unwrap().started[0].1;
    f.tick().await;
    assert_eq!(f.status(first).await, RunStatus::SucceededSilently);
    assert_eq!(f.status(second).await, RunStatus::Succeeded);
    assert_eq!(f.exec.count(), 1);
    assert_eq!(f.exec.calls()[0].params["title"], "B");
    assert_eq!(
        f.svc.health(wf.id).await.unwrap().status,
        HealthStatus::Healthy
    );
}

#[tokio::test]
async fn a_watched_file_wakes_the_steps_only_when_it_changes() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("inbox.csv");
    std::fs::write(&path, "a,b\n").unwrap();
    let f = Fx::new().await;
    f.create(hourly(
        "Inbox",
        PreCheck::FileChanged {
            path: path.to_string_lossy().into_owned(),
        },
    ))
    .await;

    // First look: a baseline, nothing to do.
    let (_, run) = next_hour(&f).await;
    assert_eq!(f.status(run.unwrap()).await, RunStatus::SucceededSilently);
    // Unchanged.
    let (_, run) = next_hour(&f).await;
    assert_eq!(f.status(run.unwrap()).await, RunStatus::SucceededSilently);
    // Changed (same length, different content).
    std::fs::write(&path, "c,d\n").unwrap();
    let (_, run) = next_hour(&f).await;
    assert_eq!(f.status(run.unwrap()).await, RunStatus::Succeeded);
    assert_eq!(f.exec.count(), 1);
    // Gone: a failure, not "unchanged".
    std::fs::remove_file(&path).unwrap();
    let (_, run) = next_hour(&f).await;
    let run = f.run(run.unwrap()).await;
    assert_eq!(run.status, RunStatus::Failed);
    assert!(
        run.error
            .unwrap()
            .starts_with("pre-check failed: cannot read")
    );
}

#[tokio::test]
async fn pre_checks_are_validated_on_save() {
    let f = Fx::new().await;
    let codes = |spec: &WorkflowSpec| -> Vec<String> {
        f.svc
            .validate(spec)
            .into_iter()
            .filter(|p| p.severity == Severity::Error)
            .map(|p| p.code)
            .collect()
    };
    let mut spec = hourly(
        "x",
        PreCheck::PayloadMatches {
            condition: "payload.a == 1".into(),
        },
    );
    assert_eq!(codes(&spec), vec!["pre_check_needs_payload"]);
    spec.pre_check = Some(PreCheck::FileChanged {
        path: "relative/file.txt".into(),
    });
    assert_eq!(codes(&spec), vec!["pre_check_path_not_absolute"]);
    spec.pre_check = Some(PreCheck::Probe {
        kind: "has space".into(),
        params: Value::Null,
    });
    assert_eq!(codes(&spec), vec!["invalid_probe_kind"]);
    spec.pre_check = Some(feed());
    spec.preferred_model = Some("  ".into());
    spec.max_model_runs_per_day = Some(0);
    assert_eq!(codes(&spec), vec!["invalid_limit", "invalid_model"]);
    assert!(matches!(
        f.svc.create(spec).await,
        Err(AutomationError::Invalid(_))
    ));
}

fn probe_of(url: &str) -> PreCheck {
    PreCheck::Probe {
        kind: "feed.new_items".into(),
        params: json!({ "url": url }),
    }
}

#[tokio::test]
async fn choosing_a_check_starts_from_its_baseline_and_the_steps_get_what_it_found() {
    let mut f = Fx::new().await;
    let probe = Arc::new(ScriptedProbe::default());
    with_probe(&mut f, probe.clone());
    let mut spec = hourly("Digest", probe_of("https://a.example"));
    spec.pre_check = None;
    let wf = f.create(spec).await;
    next_hour(&f).await;
    assert!(probe.cursors().is_empty(), "no check yet");
    assert!(f.exec.calls()[0].ctx.check.is_none());

    f.svc
        .set_pre_check(
            wf.id,
            Some(probe_of("https://a.example")),
            Some(json!("a1")),
        )
        .await
        .unwrap();
    probe.answer(items(1, "a2"));
    let (_, run) = next_hour(&f).await;
    let given = f.exec.calls()[1].ctx.check.clone().expect("the finding");
    assert_eq!((given.found, given.items.len()), (true, 1));
    let runs = [run.unwrap()];
    assert_eq!(f.svc.pre_checks_of(&runs).await.unwrap().len(), 1);

    // The same check again keeps what it saw; another one starts afresh.
    f.svc
        .set_pre_check(
            wf.id,
            Some(probe_of("https://a.example")),
            Some(json!("a9")),
        )
        .await
        .unwrap();
    next_hour(&f).await;
    f.svc
        .set_pre_check(
            wf.id,
            Some(probe_of("https://b.example")),
            Some(json!("b1")),
        )
        .await
        .unwrap();
    assert!(
        f.svc
            .health(wf.id)
            .await
            .unwrap()
            .check
            .unwrap()
            .last_outcome
            .is_none()
    );
    next_hour(&f).await;
    f.svc.set_pre_check(wf.id, None, None).await.unwrap();
    next_hour(&f).await;
    assert_eq!(
        probe.cursors(),
        [Some(json!("a1")), Some(json!("a2")), Some(json!("b1"))]
    );
    assert_eq!(f.exec.count(), 3, "without a check it works every time");
}

#[tokio::test]
async fn saving_a_check_again_lets_it_try_without_waiting_out_its_failures() {
    let mut f = Fx::new().await;
    let probe = Arc::new(ScriptedProbe::default());
    with_probe(&mut f, probe.clone());
    let wf = f.create(hourly("Digest", feed())).await;
    probe.answer(Err("unreachable".into()));
    next_hour(&f).await;
    let state = async || f.svc.health(wf.id).await.unwrap().check.unwrap();
    assert!(state().await.backoff_until.is_some());
    f.svc
        .set_pre_check(wf.id, Some(feed()), None)
        .await
        .unwrap();
    assert!(state().await.backoff_until.is_none());
}

#[tokio::test]
async fn a_first_look_is_told_apart_from_nothing_new() {
    let mut f = Fx::new().await;
    let probe = Arc::new(ScriptedProbe::default());
    with_probe(&mut f, probe.clone());
    f.create(hourly("Digest", feed())).await;
    probe.answer(Ok(ProbeFindings {
        items: Vec::new(),
        cursor: Some(json!("c1")),
        first_look: true,
    }));
    let (_, run) = next_hour(&f).await;
    let step = f.step(run.unwrap(), PRE_CHECK_STEP).await;
    assert_eq!(step.output.unwrap()["first_look"], true);
    next_hour(&f).await;
    assert_eq!(probe.cursors(), [None, Some(json!("c1"))]);
}

/// While the work a change started is unfinished, another look would find the
/// same change again.
#[tokio::test]
async fn no_second_look_while_a_run_is_unfinished() {
    let mut f = Fx::new().await;
    let probe = Arc::new(ScriptedProbe::default());
    with_probe(&mut f, probe.clone());
    let mut spec = hourly("Digest", feed());
    let gate = StepKind::Approval {
        prompt: "Go on?".into(),
        timeout_secs: None,
        if_unanswered: IfUnanswered::Deny,
        on_reject: None,
    };
    spec.steps = vec![Step::new("gate", gate)];
    spec.entry = "gate".into();
    f.create(spec).await;
    probe.answer(items(1, "c1"));
    probe.answer(items(1, "c1"));
    let (_, run) = next_hour(&f).await;
    assert_eq!(f.status(run.unwrap()).await, RunStatus::WaitingApproval);
    let (report, run) = next_hour(&f).await;
    assert!(run.is_none(), "{report:?}");
    assert_eq!(probe.cursors().len(), 1);
}
