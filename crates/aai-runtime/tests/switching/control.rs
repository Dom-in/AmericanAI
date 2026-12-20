//! Pause, blockers and limits.

use super::*;

#[tokio::test]
async fn pause_takes_effect_between_steps_and_resume_continues() {
    let (r, _db) = rig().await;
    r.fake.add(
        "Anthropic",
        "claude",
        None,
        true,
        vec![
            Step::Call("c1", "write_file", json!({"path": "a.rs"})),
            Step::Say("Finished after resume."),
        ],
    );
    let run = r.engine.start(start("Write a.rs")).await.unwrap();
    r.paused.store(true, Ordering::SeqCst);
    let rep = r.engine.run(run.id).await.unwrap();
    assert_eq!(rep.run.status, AgentStatus::Paused);
    assert_eq!(
        rep.run.state.status_reason.as_deref(),
        Some("paused by owner")
    );
    assert!(r.fake.calls.lock().is_empty(), "nothing runs while paused");
    assert!(matches!(
        r.engine.store().handovers(run.id).await.unwrap()[0].reason,
        HandoverReason::Paused
    ));

    r.paused.store(false, Ordering::SeqCst);
    let rep = r.engine.run(run.id).await.unwrap();
    assert_eq!(rep.run.status, AgentStatus::Completed);
    assert_eq!(r.tools.count("write_file"), 1);
}

#[tokio::test]
async fn agent_can_report_a_blocker_and_stops() {
    let (r, _db) = rig().await;
    let mut events = r.bus.subscribe();
    r.fake.add(
        "Anthropic",
        "claude",
        None,
        true,
        vec![Step::Call(
            "b",
            "report_blocker",
            json!({"reason": "No access to the staging database", "needs": "credentials"}),
        )],
    );
    let run = r.engine.start(start("Verify staging")).await.unwrap();
    let rep = r.engine.run(run.id).await.unwrap();
    assert_eq!(rep.run.status, AgentStatus::Blocked);
    assert_eq!(
        rep.run.state.notes.blockers,
        vec!["No access to the staging database"]
    );
    let ks = kinds(&mut events);
    assert!(ks.contains(&EventKind::AgentBlocked) && ks.contains(&EventKind::AgentRequestedHelp));
    assert!(AgentStatus::Blocked.needs_attention());
}

#[tokio::test]
async fn runaway_loops_are_stopped_by_the_step_limit() {
    let db = Db::open_in_memory().await.unwrap();
    let r = rig_on(
        &db,
        Arc::new(Fake::default()),
        Arc::new(Tools::default()),
        EngineConfig {
            max_steps: 5,
            // The step limit is what is under test; the loop breaker would
            // otherwise park this run first (see `loops.rs`).
            loop_guard: LoopGuardConfig::disabled(),
            ..Default::default()
        },
    );
    let script = (0..50)
        .map(|i| {
            Step::Call(
                Box::leak(format!("c{i}").into_boxed_str()),
                "read_file",
                json!({"path": "a.rs"}),
            )
        })
        .collect();
    r.fake.add("Anthropic", "claude", None, true, script);
    let run = r.engine.start(start("Loop forever")).await.unwrap();
    let rep = r.engine.run(run.id).await.unwrap();
    assert_eq!(rep.run.status, AgentStatus::Failed);
    assert!(rep.run.state.status_reason.unwrap().contains("step limit"));
    assert_eq!(r.fake.calls.lock().len(), 5);
}

#[tokio::test]
async fn a_run_cannot_be_executed_twice_at_once() {
    let (r, _db) = rig().await;
    r.fake.add(
        "Anthropic",
        "claude",
        None,
        true,
        vec![Step::Call("c1", "write_file", json!({"path": "a.rs"}))],
    );
    r.tools.hang_writes.store(true, Ordering::SeqCst);
    let run = r.engine.start(start("Write")).await.unwrap();
    let e = r.engine.clone();
    let first = tokio::spawn(async move { e.run(run.id).await });
    while r.tools.hung.load(Ordering::SeqCst) == 0 {
        tokio::task::yield_now().await;
    }
    assert!(matches!(
        r.engine.run(run.id).await,
        Err(RuntimeError::AlreadyRunning(_))
    ));
    first.abort();
}
