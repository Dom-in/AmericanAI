//! Moving work between models and providers when one fails.

use super::*;

#[tokio::test]
async fn stays_on_one_model_while_it_is_healthy() {
    let (r, _db) = rig().await;
    r.fake.add(
        "Anthropic",
        "claude",
        None,
        true,
        vec![
            Step::Call("c1", "read_file", json!({"path": "a.rs"})),
            Step::Say("All done."),
        ],
    );
    r.fake.add("Google", "gemini", None, true, vec![]);
    let run = r.engine.start(start("Review a.rs")).await.unwrap();
    let rep = r.engine.run(run.id).await.unwrap();
    assert_eq!(rep.run.status, AgentStatus::Completed);
    assert_eq!(rep.run.state.result.as_deref(), Some("All done."));
    assert!(rep.switches.is_empty());
    assert!(
        r.fake.requests_to("gemini").is_empty(),
        "must not switch without a reason"
    );
    assert_eq!(rep.run.state.model_switches, 0);
}

#[tokio::test]
async fn usage_limit_moves_work_to_another_provider_with_state_intact() {
    let (r, _db) = rig().await;
    let mut events = r.bus.subscribe();
    r.fake.add(
        "Anthropic",
        "claude",
        None,
        true,
        vec![
            Step::Call("c1", "write_file", json!({"path": "src/parser.rs"})),
            progress(
                "c2",
                "Wrote the tokenizer",
                "Use a hand-written lexer",
                "Write parser tests",
            ),
            Step::Fail(FailureKind::AccountUnavailable, "quota_exhausted"),
        ],
    );
    r.fake.add(
        "Google",
        "gemini",
        None,
        true,
        vec![Step::Say("Parser finished and tested.")],
    );

    let run = r.engine.start(start("Build the parser")).await.unwrap();
    let rep = r.engine.run(run.id).await.unwrap();

    assert_eq!(rep.run.status, AgentStatus::Completed);
    assert_eq!(rep.switches.len(), 1);
    assert_eq!(rep.switches[0].0.as_ref().unwrap().model_id, "claude");
    assert_eq!(rep.switches[0].1.model_id, "gemini");
    assert_eq!(rep.run.state.model_switches, 1);

    // The handover was persisted, with the reason and the recorded state.
    let h = &r.engine.store().handovers(run.id).await.unwrap()[0];
    assert!(matches!(h.reason, HandoverReason::UsageLimit { .. }));
    assert_eq!(h.from_model.as_ref().unwrap().model_id, "claude");
    assert_eq!(h.work_completed, vec!["Wrote the tokenizer"]);
    assert_eq!(h.decisions, vec!["Use a hand-written lexer"]);
    assert_eq!(h.files_modified, vec!["src/parser.rs"]);
    assert_eq!(
        h.next_recommended_action.as_deref(),
        Some("Write parser tests")
    );
    assert_eq!(
        h.last_completed_action.as_deref(),
        Some("Wrote the tokenizer")
    );

    // The replacement model received everything needed to continue.
    let to_gemini = &r.fake.requests_to("gemini")[0];
    let sys = to_gemini.system.as_ref().unwrap();
    for needle in [
        "Ada",
        "Rust Developer",
        "Build the parser",
        "Handover report",
        "usage limit reached",
        "Wrote the tokenizer",
        "Use a hand-written lexer",
        "src/parser.rs",
        "Write parser tests",
        "Anthropic / claude",
    ] {
        assert!(
            sys.contains(needle),
            "replacement context is missing {needle:?}"
        );
    }
    // ...including the full transcript: same conversation the first model had.
    let last_to_claude = r.fake.requests_to("claude").pop().unwrap();
    assert_eq!(
        to_gemini.messages, last_to_claude.messages,
        "conversation must be identical across the switch"
    );
    assert_eq!(to_gemini.model, "gemini");

    // Completed work was not repeated.
    assert_eq!(r.tools.count("write_file"), 1);

    // Event order: the handover is recorded before the switch.
    let ks = kinds(&mut events);
    let pos = |k: EventKind| {
        ks.iter()
            .position(|x| *x == k)
            .unwrap_or_else(|| panic!("missing {k:?} in {ks:?}"))
    };
    assert!(pos(EventKind::AgentStarted) < pos(EventKind::AgentHandover));
    assert!(pos(EventKind::AgentHandover) < pos(EventKind::AgentModelSwitched));
    assert!(pos(EventKind::AgentModelSwitched) < pos(EventKind::AgentCompleted));
}

#[tokio::test]
async fn rate_limit_switches_between_two_accounts_of_the_same_provider() {
    let (r, _db) = rig().await;
    // Same provider and model id, different accounts.
    let a = r.fake.add(
        "Anthropic",
        "claude",
        None,
        true,
        vec![Step::Fail(FailureKind::Transient, "rate_limited")],
    );
    let b = r.fake.add(
        "Anthropic",
        "claude",
        None,
        true,
        vec![Step::Say("Finished on the second account.")],
    );
    assert_ne!(a.account_id, b.account_id);
    let run = r.engine.start(start("Summarise the design")).await.unwrap();
    let rep = r.engine.run(run.id).await.unwrap();
    assert_eq!(rep.run.status, AgentStatus::Completed);
    assert_eq!(
        rep.run.state.current_model.as_ref().unwrap().account_id,
        b.account_id
    );
    assert!(matches!(
        r.engine.store().handovers(run.id).await.unwrap()[0].reason,
        HandoverReason::ProviderUnavailable { .. }
    ));
}

#[tokio::test]
async fn provider_outage_falls_through_a_chain_of_providers() {
    let (r, _db) = rig().await;
    r.fake.add(
        "Anthropic",
        "claude",
        None,
        true,
        vec![Step::Fail(FailureKind::Transient, "server")],
    );
    r.fake.add(
        "Google",
        "gemini",
        None,
        true,
        vec![Step::Fail(FailureKind::AccountUnavailable, "auth")],
    );
    r.fake.add(
        "DeepSeek",
        "deepseek",
        None,
        true,
        vec![Step::Fail(FailureKind::Transient, "network")],
    );
    r.fake.add(
        "Ollama",
        "qwen-local",
        None,
        true,
        vec![Step::Say("Completed locally.")],
    );
    let run = r.engine.start(start("Classify the logs")).await.unwrap();
    let rep = r.engine.run(run.id).await.unwrap();
    assert_eq!(rep.run.status, AgentStatus::Completed);
    let path: Vec<_> = rep
        .switches
        .iter()
        .map(|(_, to)| to.model_id.as_str())
        .collect();
    assert_eq!(path, ["gemini", "deepseek", "qwen-local"]);
    assert_eq!(r.engine.store().handovers(run.id).await.unwrap().len(), 3);
    // A failed model is never retried within the same activation.
    assert_eq!(r.fake.requests_to("claude").len(), 1);
}

#[tokio::test]
async fn bad_request_fails_the_run_without_switching() {
    let (r, _db) = rig().await;
    r.fake.add(
        "Anthropic",
        "claude",
        None,
        true,
        vec![Step::Fail(FailureKind::Fatal, "invalid_request")],
    );
    r.fake.add("Google", "gemini", None, true, vec![]);
    let run = r.engine.start(start("x")).await.unwrap();
    let rep = r.engine.run(run.id).await.unwrap();
    assert_eq!(rep.run.status, AgentStatus::Failed);
    assert!(rep.switches.is_empty());
    assert!(r.fake.requests_to("gemini").is_empty());
    assert!(rep.run.finished_at.is_some());
}

#[tokio::test]
async fn replacement_without_tool_support_is_never_chosen() {
    let (r, _db) = rig().await;
    r.fake.add(
        "Anthropic",
        "claude",
        None,
        true,
        vec![Step::Fail(
            FailureKind::AccountUnavailable,
            "quota_exhausted",
        )],
    );
    r.fake.add("Local", "tiny-no-tools", None, false, vec![]);
    r.fake.add(
        "Mistral",
        "mistral",
        None,
        true,
        vec![Step::Say("Done with tools available.")],
    );
    let run = r.engine.start(start("Edit the config")).await.unwrap();
    let rep = r.engine.run(run.id).await.unwrap();
    assert_eq!(rep.run.status, AgentStatus::Completed);
    assert_eq!(rep.run.state.current_model.unwrap().model_id, "mistral");
    assert!(r.fake.requests_to("tiny-no-tools").is_empty());
}
