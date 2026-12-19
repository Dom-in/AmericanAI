//! Crash recovery.

use super::*;

/// Simulate the process dying while a tool call is in flight, then restart
/// against the same database file.
#[tokio::test]
async fn restart_recovers_an_interrupted_agent_without_repeating_a_write() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("americanai.db");
    let run_id: RunId;
    {
        let db = Db::open(&path).await.unwrap();
        let r = rig_on(
            &db,
            Arc::new(Fake::default()),
            Arc::new(Tools::default()),
            EngineConfig::default(),
        );
        r.fake.add(
            "Anthropic",
            "claude",
            None,
            true,
            vec![
                progress(
                    "p",
                    "Designed the release plan",
                    "Ship as 1.0.0",
                    "Publish the release",
                ),
                Step::Call("pub1", "write_file", json!({"path": "CHANGELOG.md"})),
            ],
        );
        r.tools.hang_writes.store(true, Ordering::SeqCst);
        let run = r.engine.start(start("Prepare the release")).await.unwrap();
        run_id = run.id;
        let e = r.engine.clone();
        let task = tokio::spawn(async move { e.run(run_id).await });
        while r.tools.hung.load(Ordering::SeqCst) == 0 {
            tokio::task::yield_now().await;
        }
        task.abort(); // the "crash": no cleanup code runs
        let _ = task.await;
        assert_eq!(
            r.engine.store().get(run_id).await.unwrap().status,
            AgentStatus::Coding,
            "state on disk still says the agent was working"
        );
        db.close().await;
    }

    // ---- application restarts ----
    let db = Db::open(&path).await.unwrap();
    let r = rig_on(
        &db,
        Arc::new(Fake::default()),
        Arc::new(Tools::default()),
        EngineConfig::default(),
    );
    r.fake.add(
        "Google",
        "gemini",
        None,
        true,
        vec![
            Step::Call("chk", "read_file", json!({"path": "CHANGELOG.md"})),
            Step::Say("Verified the changelog and finished."),
        ],
    );
    let mut events = r.bus.subscribe();

    let recovered = r.engine.recover_interrupted().await.unwrap();
    assert_eq!(recovered.len(), 1);
    assert_eq!(recovered[0].id, run_id);
    assert_eq!(recovered[0].status, AgentStatus::Recovering);
    assert!(kinds(&mut events).contains(&EventKind::AgentRecovered));

    let exec = r
        .engine
        .store()
        .execution(run_id, "pub1")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(exec.status, ExecutionStatus::Uncertain);
    let h = r
        .engine
        .store()
        .handovers(run_id)
        .await
        .unwrap()
        .pop()
        .unwrap();
    assert!(matches!(h.reason, HandoverReason::Interrupted));
    assert_eq!(h.uncertain_operations.len(), 1);
    assert!(h.uncertain_operations[0].contains("write_file"));
    assert_eq!(h.work_completed, vec!["Designed the release plan"]);

    let rep = r.engine.run(run_id).await.unwrap();
    assert_eq!(rep.run.status, AgentStatus::Completed);
    assert_eq!(
        r.tools.count("write_file"),
        0,
        "an uncertain write must not be re-run automatically"
    );
    assert_eq!(
        r.tools.count("read_file"),
        1,
        "the new model verified the state instead"
    );

    // The original account is gone after the restart, so the run also moved to
    // a different provider. The new model was still told exactly what happened.
    assert_eq!(rep.switches.len(), 1);
    let first = &r.fake.requests_to("gemini")[0];
    let sys = first.system.as_ref().unwrap();
    assert!(
        sys.contains("Handover report")
            && sys.contains("UNKNOWN outcome")
            && sys.contains("Designed the release plan")
            && sys.contains("Publish the release"),
        "{sys}"
    );
    // The transcript's last message (only the runtime's progress notes follow it).
    let transcript = &first.messages[..first.messages.len() - trailing_progress(&first.messages)];
    let last = transcript.last().unwrap();
    assert!(
        matches!(&last.content[0], ContentPart::ToolResult { content, is_error: true, .. } if content.contains("OUTCOME UNKNOWN"))
    );
}

#[tokio::test]
async fn a_finished_action_is_not_repeated_when_its_result_was_not_yet_delivered() {
    let (r, _db) = rig().await;
    r.fake.add(
        "Anthropic",
        "claude",
        None,
        true,
        vec![Step::Calls(vec![
            ("pub", "publish", json!({"version": "1.0.0"})),
            ("rd", "read_file", json!({"path": "a.rs"})),
        ])],
    );
    let run = r.engine.start(start("Publish 1.0.0")).await.unwrap();

    // Drive one model turn by hand, then record that `publish` finished, as if
    // the process died right after the tool returned and before the result
    // reached the transcript.
    r.tools.hang_writes.store(false, Ordering::SeqCst);
    let store = r.engine.store().clone();
    let mut stored = store.get(run.id).await.unwrap();
    stored.status = AgentStatus::Working;
    stored.state.steps = 1;
    store.save(&mut stored).await.unwrap();
    store
        .append_message(
            run.id,
            &Message {
                role: Role::Assistant,
                content: vec![
                    ContentPart::ToolCall {
                        id: "pub".into(),
                        name: "publish".into(),
                        arguments: json!({"version": "1.0.0"}),
                    },
                    ContentPart::ToolCall {
                        id: "rd".into(),
                        name: "read_file".into(),
                        arguments: json!({"path": "a.rs"}),
                    },
                ],
            },
        )
        .await
        .unwrap();
    let rec = |id: &str, tool: &str, effect| ToolExecution {
        run_id: run.id,
        call_id: id.into(),
        tool: tool.into(),
        arguments: json!({}),
        effect,
        status: ExecutionStatus::Started,
        result: None,
        started_at: aai_core::now(),
        finished_at: None,
    };
    store
        .begin_execution(&rec("pub", "publish", ToolEffect::External))
        .await
        .unwrap();
    store
        .finish_execution(
            run.id,
            "pub",
            ExecutionStatus::Succeeded,
            Some(&ToolOutput::ok("published v1.0.0")),
        )
        .await
        .unwrap();
    store
        .begin_execution(&rec("rd", "read_file", ToolEffect::Read))
        .await
        .unwrap(); // started, never finished

    r.fake.models.lock()[0].script = vec![Step::Say("Release is out.")].into();
    r.engine.recover_interrupted().await.unwrap();
    let rep = r.engine.run(run.id).await.unwrap();
    assert_eq!(rep.run.status, AgentStatus::Completed);
    assert_eq!(
        r.tools.count("publish"),
        0,
        "publish already succeeded and must not run again"
    );
    assert_eq!(
        r.tools.count("read_file"),
        1,
        "a read-only call with an unknown outcome is safely repeated"
    );

    // The model saw the recorded result of the publish, not a second execution.
    let req = r.fake.requests_to("claude").pop().unwrap();
    let results: HashMap<String, String> = req
        .messages
        .iter()
        .flat_map(|m| &m.content)
        .filter_map(|p| match p {
            ContentPart::ToolResult {
                call_id, content, ..
            } => Some((call_id.clone(), content.clone())),
            _ => None,
        })
        .collect();
    assert_eq!(results["pub"], "published v1.0.0");
    assert_eq!(results["rd"], "fn main() {}");
}

#[tokio::test]
async fn recovery_ignores_runs_that_were_not_mid_execution() {
    let (r, _db) = rig().await;
    r.fake
        .add("Anthropic", "claude", None, true, vec![Step::Say("done")]);
    let finished = r.engine.start(start("a")).await.unwrap();
    r.engine.run(finished.id).await.unwrap();
    let _never_started = r.engine.start(start("b")).await.unwrap();
    assert!(r.engine.recover_interrupted().await.unwrap().is_empty());
}
