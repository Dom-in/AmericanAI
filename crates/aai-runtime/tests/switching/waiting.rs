//! Waiting for a compatible model, fitting context to a smaller window, and
//! many agents switching at once.

use super::*;

#[tokio::test]
async fn waits_when_no_compatible_model_exists_then_resumes_when_one_returns() {
    let (r, _db) = rig().await;
    r.fake.add(
        "Anthropic",
        "claude",
        None,
        true,
        vec![progress(
            "p",
            "Analysed the schema",
            "Keep UUIDs",
            "Write the migration",
        )],
    );
    r.fake.add("Local", "tiny-no-tools", None, false, vec![]);
    let run = r.engine.start(start("Migrate the database")).await.unwrap();

    r.fake.models.lock()[0].script.push_back(Step::Fail(
        FailureKind::AccountUnavailable,
        "quota_exhausted",
    ));
    let rep = r.engine.run(run.id).await.unwrap();
    assert_eq!(rep.run.status, AgentStatus::WaitingForResources);
    assert!(
        rep.run
            .state
            .status_reason
            .as_ref()
            .unwrap()
            .contains("no available model")
    );
    assert!(rep.run.state.current_model.is_none());
    assert_eq!(r.engine.waiting_for_resources().await.unwrap().len(), 1);

    // Still waiting if tried again while nothing has changed: no busy loop, no failure.
    r.fake.set_down(
        "claude",
        Some((FailureKind::AccountUnavailable, "quota_exhausted")),
    );
    let rep = r.engine.run(run.id).await.unwrap();
    assert_eq!(rep.run.status, AgentStatus::WaitingForResources);

    // The account recovers: the same run continues from its checkpoint.
    r.fake.set_down("claude", None);
    r.fake.models.lock()[0]
        .script
        .push_back(Step::Say("Migration written."));
    let rep = r.engine.run(run.id).await.unwrap();
    assert_eq!(rep.run.status, AgentStatus::Completed);
    let resumed = r.fake.requests_to("claude").pop().unwrap();
    assert!(
        resumed.system.unwrap().contains("Analysed the schema"),
        "progress survived the wait"
    );
}

#[tokio::test]
async fn replacement_with_a_smaller_context_window_gets_a_fitted_context() {
    let (r, _db) = rig().await;
    // Build a long history on a large-context model, then lose it.
    let mut script: Vec<Step> = (0..30)
        .map(|i| {
            Step::Call(
                Box::leak(format!("r{i}").into_boxed_str()),
                "read_file",
                json!({"path": format!("file{i}.rs"), "pad": "x".repeat(600)}),
            )
        })
        .collect();
    script.push(progress(
        "p",
        "Read all thirty files",
        "Split the module in two",
        "Create lexer.rs",
    ));
    script.push(Step::Fail(
        FailureKind::AccountUnavailable,
        "quota_exhausted",
    ));
    r.fake
        .add("Anthropic", "claude-big", Some(200_000), true, script);
    r.fake.add(
        "Ollama",
        "small-local",
        Some(4_000),
        true,
        vec![Step::Say("Split complete.")],
    );

    let run = r
        .engine
        .start(start("Refactor the lexer module"))
        .await
        .unwrap();
    let rep = r.engine.run(run.id).await.unwrap();
    assert_eq!(rep.run.status, AgentStatus::Completed);

    let big = r.fake.requests_to("claude-big").pop().unwrap();
    let small = &r.fake.requests_to("small-local")[0];
    assert!(
        big.estimate_tokens() > 4_000,
        "test setup: history must exceed the small window"
    );
    assert!(
        small.estimate_tokens() <= 4_000,
        "request must fit the replacement's window, got {}",
        small.estimate_tokens()
    );
    assert!(small.messages.len() < big.messages.len());
    assert_eq!(
        small.messages[0], big.messages[0],
        "the original instruction is kept"
    );
    let sys = small.system.as_ref().unwrap();
    assert!(
        sys.contains("Read all thirty files")
            && sys.contains("Split the module in two")
            && sys.contains("Create lexer.rs"),
        "structured state survives trimming"
    );
    // No tool result is separated from its call.
    for (i, m) in small.messages.iter().enumerate() {
        if m.role == Role::Tool {
            assert_eq!(small.messages[i - 1].role, Role::Assistant);
        }
    }
    // The stored transcript itself is never truncated.
    assert!(r.engine.store().message_count(run.id).await.unwrap() > 60);
}

#[tokio::test]
async fn many_agents_switch_at_the_same_time_without_mixing_state() {
    let (r, _db) = rig().await;
    r.fake.add("Anthropic", "claude", None, true, vec![]);
    r.fake.add("Google", "gemini", None, true, vec![]);
    r.fake.set_down(
        "claude",
        Some((FailureKind::AccountUnavailable, "quota_exhausted")),
    );

    let mut ids = vec![];
    for i in 0..12 {
        ids.push(
            r.engine
                .start(start(&format!("Objective number {i:02}")))
                .await
                .unwrap()
                .id,
        );
    }
    let handles: Vec<_> = ids
        .iter()
        .map(|id| {
            let e = r.engine.clone();
            let id = *id;
            tokio::spawn(async move { e.run(id).await })
        })
        .collect();
    for h in handles {
        let rep = h.await.unwrap().unwrap();
        assert_eq!(rep.run.status, AgentStatus::Completed);
        assert_eq!(rep.run.state.model_switches, 1);
    }
    for (i, id) in ids.iter().enumerate() {
        let hs = r.engine.store().handovers(*id).await.unwrap();
        assert_eq!(hs.len(), 1);
        assert_eq!(hs[0].run_id, *id);
        assert_eq!(hs[0].objective, format!("Objective number {i:02}"));
    }
    // Each request to the replacement carried exactly one run's objective.
    let reqs = r.fake.requests_to("gemini");
    assert_eq!(reqs.len(), 12);
    let mut seen = std::collections::HashSet::new();
    for req in reqs {
        let sys = req.system.unwrap();
        assert_eq!(
            sys.matches("Objective number").count(),
            1,
            "exactly one run's objective per request: {sys}"
        );
        let at = sys.find("Objective number").unwrap();
        seen.insert(sys[at..at + 19].to_string());
    }
    assert_eq!(
        seen.len(),
        12,
        "every run reached the replacement with its own objective"
    );
}

/// The owner's report: one local model, chat works, work "waits" with only
/// "all options exhausted: ...: already failed for this work". The reason
/// must name the model and say what went wrong with it.
#[tokio::test]
async fn the_only_model_failing_says_which_model_and_why() {
    for (kind, code, says) in [
        (
            FailureKind::ModelIncompatible,
            "no_tool_support",
            LOST_NO_TOOLS,
        ),
        (
            FailureKind::ModelIncompatible,
            "tool_call_unreadable",
            LOST_BAD_TOOL_CALLS,
        ),
        (FailureKind::Transient, "timeout", LOST_NO_ANSWER),
        (
            FailureKind::ModelIncompatible,
            "context_too_long",
            LOST_FAILED,
        ),
    ] {
        let (r, _db) = rig().await;
        r.fake.add(
            "Ollama (Ollama)",
            "qwen3.5:4b",
            None,
            true,
            vec![Step::Fail(kind, code)],
        );
        let run = r.engine.start(start("Fix the login bug")).await.unwrap();

        let rep = r.engine.run(run.id).await.unwrap();
        assert_eq!(rep.run.status, AgentStatus::WaitingForResources, "{code}");
        let reason = rep.run.state.status_reason.clone().unwrap();
        assert!(
            reason.starts_with(&format!("qwen3.5:4b on \"Ollama (Ollama)\" {says}")),
            "{code}: {reason}"
        );
        // The provider's own words stay, for "Details".
        assert!(
            reason.ends_with(&format!("Last error: {code} on qwen3.5:4b")),
            "{reason}"
        );
        assert_eq!(
            rep.run.state.stop_cause,
            Some(StopCause::Model { code: code.into() })
        );

        // Not "failed for this work" for good: the next activation asks the
        // same model again, and the work goes on when it answers.
        r.fake.models.lock()[0]
            .script
            .push_back(Step::Say("Fixed the login bug."));
        let rep = r.engine.run(run.id).await.unwrap();
        assert_eq!(rep.run.status, AgentStatus::Completed, "{code}");
        assert_eq!(r.fake.requests_to("qwen3.5:4b").len(), 2);
    }
}

/// A usage limit keeps the router's text: it says when the limit ends.
#[tokio::test]
async fn a_usage_limit_on_the_only_model_keeps_the_routers_text() {
    let (r, _db) = rig().await;
    r.fake.add(
        "Anthropic",
        "claude",
        None,
        true,
        vec![Step::Fail(FailureKind::AccountUnavailable, "rate_limited")],
    );
    let run = r.engine.start(start("Fix the login bug")).await.unwrap();
    let rep = r.engine.run(run.id).await.unwrap();
    assert_eq!(rep.run.status, AgentStatus::WaitingForResources);
    assert_eq!(
        rep.run.state.status_reason.as_deref(),
        Some("no available model satisfies the requirements")
    );
}
