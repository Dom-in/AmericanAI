//! The loop breaker: repeated identical tool calls earn a note, then park
//! the run for a person. Never a silent kill.

use super::*;

fn same_read(n: usize) -> Vec<Step> {
    (0..n)
        .map(|i| {
            Step::Call(
                Box::leak(format!("r{i}").into_boxed_str()),
                "read_file",
                json!({"path": "a.rs"}),
            )
        })
        .collect()
}

fn texts(transcript: &[Message]) -> Vec<String> {
    transcript
        .iter()
        .filter(|m| m.role == Role::User)
        .flat_map(|m| &m.content)
        .filter_map(|p| match p {
            ContentPart::Text { text } => Some(text.clone()),
            _ => None,
        })
        .collect()
}

fn loop_stages(rx: &mut tokio::sync::broadcast::Receiver<aai_core::Event>) -> Vec<String> {
    let mut out = vec![];
    while let Ok(e) = rx.try_recv() {
        if e.kind == EventKind::AgentLoopDetected {
            out.push(e.payload["stage"].as_str().unwrap_or("?").to_string());
        }
    }
    out
}

#[tokio::test]
async fn a_repeating_run_is_warned_then_parked_for_a_person() {
    let (r, _db) = rig().await;
    let mut events = r.bus.subscribe();
    r.fake.add("Anthropic", "claude", None, true, same_read(50));
    let run = r.engine.start(start("Read the file")).await.unwrap();
    let rep = r.engine.run(run.id).await.unwrap();

    assert_eq!(rep.run.status, AgentStatus::Blocked, "parked, not failed");
    assert!(rep.run.status.needs_attention());
    let reason = rep.run.state.status_reason.clone().unwrap();
    assert!(reason.contains("loop breaker"), "{reason}");
    assert!(reason.contains("read_file"), "{reason}");
    assert!(rep.run.state.notes.blockers.contains(&reason));
    // Default thresholds: warned at the 3rd identical call, parked at the 5th.
    assert_eq!(r.tools.count("read_file"), 5);
    assert_eq!(r.fake.calls.lock().len(), 5);

    let transcript = r.engine.store().messages(run.id).await.unwrap();
    let notes: Vec<_> = texts(&transcript)
        .into_iter()
        .filter(|t| t.starts_with("Note from AmericanAI"))
        .collect();
    assert_eq!(notes.len(), 1, "one note, not one per repeat");
    assert!(notes[0].contains("`read_file` 3 times"), "{}", notes[0]);
    // The model saw the note before it was parked.
    let after_note = r.fake.requests_to("claude")[3].messages.clone();
    assert!(
        texts(&after_note)
            .iter()
            .any(|t| t.starts_with("Note from"))
    );

    let mut all = vec![];
    while let Ok(e) = events.try_recv() {
        all.push(e);
    }
    let stages: Vec<_> = all
        .iter()
        .filter(|e| e.kind == EventKind::AgentLoopDetected)
        .map(|e| e.payload["stage"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(stages, ["warned", "parked"]);
    let parked = all
        .iter()
        .find(|e| e.kind == EventKind::AgentLoopDetected && e.payload["stage"] == "parked")
        .unwrap();
    assert_eq!(parked.payload["run_id"], json!(run.id));
    assert_eq!(parked.payload["count"], 5);
    assert!(all.iter().any(|e| e.kind == EventKind::AgentBlocked));
}

#[tokio::test]
async fn a_parked_run_resumes_with_a_clean_slate() {
    let (r, _db) = rig().await;
    let mut script = same_read(5);
    script.push(Step::Say("Done another way."));
    r.fake.add("Anthropic", "claude", None, true, script);
    let run = r.engine.start(start("Read the file")).await.unwrap();
    assert_eq!(
        r.engine.run(run.id).await.unwrap().run.status,
        AgentStatus::Blocked
    );
    let stored = r.engine.store().get(run.id).await.unwrap();
    assert_eq!(stored.state.loop_guard, LoopGuardState::default());

    let rep = r.engine.run(run.id).await.unwrap();
    assert_eq!(rep.run.status, AgentStatus::Completed);
    assert_eq!(rep.run.state.result.as_deref(), Some("Done another way."));
}

#[tokio::test]
async fn different_arguments_or_results_are_not_a_loop() {
    let (r, _db) = rig().await;
    let mut script: Vec<Step> = (0..12)
        .map(|i| {
            Step::Call(
                Box::leak(format!("r{i}").into_boxed_str()),
                "read_file",
                json!({"path": format!("file{i}.rs")}),
            )
        })
        .collect();
    script.push(Step::Say("Read them all."));
    r.fake.add("Anthropic", "claude", None, true, script);
    let mut events = r.bus.subscribe();
    let run = r.engine.start(start("Read every file")).await.unwrap();
    let rep = r.engine.run(run.id).await.unwrap();
    assert_eq!(rep.run.status, AgentStatus::Completed);
    assert!(loop_stages(&mut events).is_empty());
}

#[tokio::test]
async fn exempt_tools_may_repeat() {
    let (r, _db) = rig().await;
    r.tools.reads_exempt.store(true, Ordering::SeqCst);
    let mut script = same_read(10);
    script.push(Step::Say("The build finished."));
    r.fake.add("Anthropic", "claude", None, true, script);
    let mut events = r.bus.subscribe();
    let run = r.engine.start(start("Poll the build")).await.unwrap();
    let rep = r.engine.run(run.id).await.unwrap();
    assert_eq!(rep.run.status, AgentStatus::Completed);
    assert!(loop_stages(&mut events).is_empty());
}

#[tokio::test]
async fn thresholds_are_configurable() {
    let db = Db::open_in_memory().await.unwrap();
    let r = rig_on(
        &db,
        Arc::new(Fake::default()),
        Arc::new(Tools::default()),
        EngineConfig {
            loop_guard: LoopGuardConfig {
                window: 10,
                warn_at: 2,
                park_at: 3,
            },
            ..Default::default()
        },
    );
    r.fake.add("Anthropic", "claude", None, true, same_read(50));
    let run = r.engine.start(start("Read")).await.unwrap();
    let rep = r.engine.run(run.id).await.unwrap();
    assert_eq!(rep.run.status, AgentStatus::Blocked);
    assert_eq!(r.tools.count("read_file"), 3);
}

#[tokio::test]
async fn the_note_follows_every_result_of_a_parallel_step() {
    let (r, _db) = rig().await;
    let args = json!({"path": "a.rs"});
    r.fake.add(
        "Anthropic",
        "claude",
        None,
        true,
        vec![
            Step::Calls(vec![
                ("p1", "read_file", args.clone()),
                ("p2", "read_file", args.clone()),
                ("p3", "read_file", args.clone()),
                ("p4", "write_file", json!({"path": "b.rs"})),
            ]),
            Step::Say("Done."),
        ],
    );
    let run = r.engine.start(start("Read")).await.unwrap();
    let rep = r.engine.run(run.id).await.unwrap();
    assert_eq!(rep.run.status, AgentStatus::Completed);
    let transcript = r.engine.store().messages(run.id).await.unwrap();
    let assistant = transcript
        .iter()
        .position(|m| m.role == Role::Assistant)
        .unwrap();
    // assistant, four results, then the note.
    let note = &transcript[assistant + 5];
    assert_eq!(note.role, Role::User);
    assert!(texts(std::slice::from_ref(note))[0].starts_with("Note from AmericanAI"));
    assert!(
        transcript[assistant + 1..assistant + 5]
            .iter()
            .all(|m| m.role != Role::User)
    );
}
