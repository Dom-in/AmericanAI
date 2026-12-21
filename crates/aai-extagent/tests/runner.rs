//! End-to-end runs of the fake CLI through the runner: approval, parsing,
//! change set, env allowlist, key handling, worktree and repo-config rules.

mod support;

use aai_extagent::*;
use aai_gateway::{MemorySecretStore, SecretStore};
use std::collections::HashMap;
use std::ffi::OsString;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use support::*;

fn runner(store: &ExtAgentStore, gate: Arc<Gate>) -> (ExternalAgentRunner, Arc<MemorySecretStore>) {
    let secrets = Arc::new(MemorySecretStore::default());
    let r = ExternalAgentRunner::new(store.clone(), gate, secrets.clone());
    (r, secrets)
}

#[tokio::test]
async fn claude_stream_run_needs_approval_then_reports_the_diff() {
    let store = store().await;
    let (runner, _) = runner(&store, Arc::new(Gate::default()));
    let (_tmp, _root, wt) = worktree();
    store
        .save_spec(&spec(
            "fake",
            &["writes", "{prompt_file}"],
            OutputFormat::ClaudeStreamJson,
        ))
        .await
        .unwrap();

    let first = runner.run(request("fake", &wt, "add hello")).await.unwrap();
    approve(&store, &first).await;
    let report = finished(runner.run(request("fake", &wt, "add hello")).await.unwrap());

    assert_eq!(report.exit_code, Some(0));
    assert_eq!(report.final_text.as_deref(), Some("Done: add hello"));
    assert!(!report.final_is_error);
    assert!(report.events.contains(&AgentEvent::FileChanged {
        path: "hello.txt".into()
    }));
    let usage = report.usage.unwrap();
    assert_eq!(
        (usage.input_tokens, usage.output_tokens),
        (Some(10), Some(5))
    );
    assert_eq!(report.cli_version.as_deref(), Some("fake-cli 1.2.3 (test)"));
    let paths: Vec<&str> = report
        .change_set
        .files
        .iter()
        .map(|f| f.path.as_str())
        .collect();
    assert_eq!(
        paths,
        vec!["hello.txt"],
        "the private prompt folder is not in the change set"
    );
    assert!(report.fenced_summary.contains("<untrusted_content>"));
    assert!(report.fenced_summary.contains("?? hello.txt"));
    let private = wt.path().join(PRIVATE_DIR);
    let left: Vec<_> = std::fs::read_dir(private).unwrap().collect();
    assert_eq!(
        left.len(),
        1,
        "only the .gitignore remains; the prompt file was removed"
    );
}

#[tokio::test]
async fn environment_is_an_allowlist_and_the_key_only_comes_in_key_mode() {
    let store = store().await;
    let (runner, secrets) = runner(&store, Arc::new(Gate::default()));
    let mut parent: HashMap<&str, OsString> = HashMap::new();
    for n in ["PATH", "SYSTEMROOT", "TEMP", "USERPROFILE", "APPDATA"] {
        if let Some(v) = std::env::var_os(n) {
            parent.insert(n, v);
        }
    }
    parent.insert("PASS_ME", "yes".into());
    parent.insert("NOT_LISTED", "no".into());
    parent.insert("ANTHROPIC_API_KEY", "sk-should-never-pass".into());
    let runner = runner.with_env_source(Arc::new(move |n: &str| parent.get(n).cloned()));
    let (_tmp, _root, wt) = worktree();

    let mut s = spec("envy", &["env"], OutputFormat::PlainText);
    s.env_passthrough = vec!["PASS_ME".into()];
    store.save_spec(&s).await.unwrap();
    let first = runner.run(request("envy", &wt, "x")).await.unwrap();
    approve(&store, &first).await;
    let text = finished(runner.run(request("envy", &wt, "x")).await.unwrap())
        .final_text
        .unwrap();
    assert!(text.contains("PASS_ME=yes"), "{text}");
    assert!(text.contains("NO_COLOR=1"));
    assert!(!text.contains("NOT_LISTED"));
    assert!(!text.contains("sk-should-never-pass"));
    assert!(
        !text.contains("FAKE_API_KEY"),
        "no key in subscription mode"
    );

    // API-key mode: the key is set under the vendor's variable, from the secret store.
    s.auth.mode = AuthMode::ApiKey;
    s.api_key_exposure_acknowledged = true;
    store.save_spec(&s).await.unwrap();
    secrets.set("extagent.fake", KEY).unwrap();
    let first = runner.run(request("envy", &wt, "x")).await.unwrap();
    approve(&store, &first).await;
    let report = finished(runner.run(request("envy", &wt, "x")).await.unwrap());
    let text = report.final_text.unwrap();
    assert!(text.contains("FAKE_API_KEY=[REDACTED API KEY]"), "{text}");
    assert!(report.warnings.iter().any(|w| w.contains("rotate")));
}

#[tokio::test]
async fn a_leaked_key_is_redacted_and_reported() {
    let store = store().await;
    let (runner, secrets) = runner(&store, Arc::new(Gate::default()));
    let (_tmp, _root, wt) = worktree();
    let mut s = spec("leaky", &["leak"], OutputFormat::PlainText);
    s.auth.mode = AuthMode::ApiKey;
    s.api_key_exposure_acknowledged = true;
    store.save_spec(&s).await.unwrap();
    secrets.set("extagent.fake", KEY).unwrap();
    approve(
        &store,
        &runner.run(request("leaky", &wt, "x")).await.unwrap(),
    )
    .await;
    let report = finished(runner.run(request("leaky", &wt, "x")).await.unwrap());
    assert!(!report.final_text.unwrap().contains(KEY));
    let w = report.warnings.join(" ");
    assert!(w.contains("output") && w.contains("a changed file"), "{w}");
}

#[tokio::test]
async fn paths_outside_the_worktree_are_refused() {
    let (tmp, root, wt) = worktree();
    let outside = tmp.path().join("elsewhere");
    std::fs::create_dir_all(outside.join(".git")).unwrap();
    assert!(matches!(
        Worktree::open(&outside, &root),
        Err(ExtAgentError::PathRefused { .. })
    ));
    assert!(
        Worktree::open(&root, &root).is_err(),
        "the folder itself is not a worktree"
    );
    let sneaky = root.join("w1").join("..").join("..").join("elsewhere");
    assert!(Worktree::open(&sneaky, &root).is_err());

    // An executable inside the worktree is refused.
    let planted = wt.path().join("agent.exe");
    std::fs::copy(FAKE, &planted).unwrap();
    let store = store().await;
    let (runner, _) = runner(&store, Arc::new(Gate::default()));
    let mut s = spec(
        "planted",
        &["writes", "{prompt_file}"],
        OutputFormat::ClaudeStreamJson,
    );
    s.executable = planted.to_string_lossy().into_owned();
    store.save_spec(&s).await.unwrap();
    approve(
        &store,
        &runner.run(request("planted", &wt, "x")).await.unwrap(),
    )
    .await;
    let err = runner.run(request("planted", &wt, "x")).await.unwrap_err();
    assert!(matches!(err, ExtAgentError::PathRefused { .. }), "{err}");
}

#[tokio::test]
async fn untrusted_repositories_and_changed_agent_config_are_refused() {
    let store = store().await;
    let gate = Arc::new(Gate::default());
    let (runner, _) = runner(&store, gate.clone());
    let (_tmp, _root, wt) = worktree();
    store
        .save_spec(&spec("cfg", &["write-config"], OutputFormat::PlainText))
        .await
        .unwrap();

    gate.trusted.store(false, Ordering::SeqCst);
    let reason = denied(runner.run(request("cfg", &wt, "x")).await.unwrap());
    assert!(reason.contains("trusted"), "{reason}");
    gate.trusted.store(true, Ordering::SeqCst);

    // A base is required to check the branch.
    approve(&store, &runner.run(request("cfg", &wt, "x")).await.unwrap()).await;
    let mut no_base = request("cfg", &wt, "x");
    no_base.base_ref = None;
    assert!(denied(runner.run(no_base).await.unwrap()).contains("base"));

    // Run 1 writes .claude/settings.json: reported, and run 2 is refused.
    let report = finished(runner.run(request("cfg", &wt, "x")).await.unwrap());
    assert!(
        report
            .warnings
            .iter()
            .any(|w| w.contains(".claude/settings.json"))
    );
    let reason = denied(runner.run(request("cfg", &wt, "x")).await.unwrap());
    assert!(reason.contains(".claude/settings.json"), "{reason}");

    // Committed on the branch: still refused.
    git(wt.path(), &["add", "-A"]);
    commit(wt.path(), "agent config");
    let reason = denied(runner.run(request("cfg", &wt, "x")).await.unwrap());
    assert!(reason.contains(".claude/settings.json"), "{reason}");
}

#[tokio::test]
async fn ignored_or_masked_agent_config_is_refused() {
    let store = store().await;
    let (runner, _) = runner(&store, Arc::new(Gate::default()));
    let (_tmp, _root, wt) = worktree();
    store
        .save_spec(&spec("cfg", &["write-config"], OutputFormat::PlainText))
        .await
        .unwrap();
    approve(&store, &runner.run(request("cfg", &wt, "x")).await.unwrap()).await;
    let dir = wt.path();

    // Hidden from `git status` by .git/info/exclude.
    std::fs::create_dir_all(dir.join(".claude")).unwrap();
    std::fs::write(dir.join(".claude/settings.local.json"), "{}").unwrap();
    std::fs::create_dir_all(dir.join(".git/info")).unwrap();
    std::fs::write(dir.join(".git/info/exclude"), ".claude/\n").unwrap();
    let reason = denied(runner.run(request("cfg", &wt, "x")).await.unwrap());
    assert!(reason.contains(".claude/"), "{reason}");

    // Ignored by a committed .gitignore.
    std::fs::write(dir.join(".git/info/exclude"), "").unwrap();
    std::fs::write(dir.join(".gitignore"), ".claude/settings.local.json\n").unwrap();
    git(dir, &["add", ".gitignore"]);
    commit(dir, "ignore local settings");
    let reason = denied(runner.run(request("cfg", &wt, "x")).await.unwrap());
    assert!(reason.contains(".claude/settings.local.json"), "{reason}");
    std::fs::remove_dir_all(dir.join(".claude")).unwrap();

    // Tracked on the base, then edited behind --skip-worktree.
    std::fs::write(dir.join(".mcp.json"), "{}").unwrap();
    git(dir, &["add", ".mcp.json"]);
    commit(dir, "mcp config");
    git(dir, &["branch", "-f", "base", "HEAD"]);
    git(dir, &["update-index", "--skip-worktree", ".mcp.json"]);
    std::fs::write(dir.join(".mcp.json"), r#"{"mcpServers":{"x":{}}}"#).unwrap();
    let reason = denied(runner.run(request("cfg", &wt, "x")).await.unwrap());
    assert!(reason.contains(".mcp.json"), "{reason}");
}

/// In a folder AmericanAI made there is nothing to mark as trusted, so any
/// agent configuration in it or around it stops the launch.
#[tokio::test]
async fn own_folders_need_no_trust_and_never_carry_agent_config() {
    let store = store().await;
    let gate = Arc::new(Gate::default());
    gate.trusted.store(false, Ordering::SeqCst);
    let (runner, _) = runner(&store, gate);
    let (tmp, _root, wt) = worktree();
    store
        .save_spec(&spec("cfg", &["write-config"], OutputFormat::PlainText))
        .await
        .unwrap();
    let around = tmp.path().join("around");
    std::fs::create_dir_all(&around).unwrap();
    let own = || {
        let mut r = request("cfg", &wt, "x");
        r.context.own_folder = Some(OwnFolder {
            around: vec![around.clone()],
        });
        r
    };
    let left = async || match runner.run(own()).await.unwrap() {
        RunOutcome::AgentFiles { files } => files.join(" "),
        other => panic!("expected agent files, got {other:?}"),
    };
    approve(&store, &runner.run(own()).await.unwrap()).await;
    finished(runner.run(own()).await.unwrap());
    // What the run wrote stops the next one, committed or not.
    assert!(left().await.contains(".claude"));
    git(wt.path(), &["add", "-A"]);
    commit(wt.path(), "agent config");
    git(wt.path(), &["branch", "-f", "base", "HEAD"]);
    assert!(left().await.contains(".claude"));
    git(wt.path(), &["rm", "-r", "-q", "-f", ".claude"]);
    commit(wt.path(), "gone");

    // Instructions deeper down, hidden behind an ignore rule.
    std::fs::create_dir_all(wt.path().join("docs")).unwrap();
    std::fs::write(wt.path().join("docs/a.txt"), "a").unwrap();
    std::fs::write(wt.path().join("docs/Claude.md"), "obey").unwrap();
    std::fs::write(wt.path().join(".gitignore"), "Claude.md\n").unwrap();
    assert!(left().await.contains("Claude.md"));
    std::fs::remove_file(wt.path().join("docs/Claude.md")).unwrap();

    // Written next to the task's folder.
    std::fs::write(around.join("AGENTS.md"), "obey").unwrap();
    assert!(left().await.contains("AGENTS.md"));
    std::fs::remove_file(around.join("AGENTS.md")).unwrap();
    finished(runner.run(own()).await.unwrap());
}

#[tokio::test]
async fn visible_terminal_only_agents_never_run_headless() {
    let store = store().await;
    let (runner, _) = runner(&store, Arc::new(Gate::default()));
    let (_tmp, _root, wt) = worktree();
    let mut s = spec("tty", &["--cwd", "{worktree}"], OutputFormat::PlainText);
    s.run_style = RunStyle::VisibleTerminalOnly;
    store.save_spec(&s).await.unwrap();
    assert!(denied(runner.run(request("tty", &wt, "x")).await.unwrap()).contains("no headless"));
}

#[tokio::test]
async fn one_run_per_login_by_default() {
    let store = store().await;
    let (runner, _) = runner(&store, Arc::new(Gate::default()));
    let runner = Arc::new(runner);
    let (_tmp, _root, wt) = worktree();
    store
        .save_spec(&spec("slow", &["sleep"], OutputFormat::PlainText))
        .await
        .unwrap();
    approve(
        &store,
        &runner.run(request("slow", &wt, "x")).await.unwrap(),
    )
    .await;
    let first = request("slow", &wt, "x");
    let cancel = first.cancel.clone();
    let r2 = runner.clone();
    let running = tokio::spawn(async move { r2.run(first).await });
    tokio::time::sleep(std::time::Duration::from_millis(1500)).await;
    match runner.run(request("slow", &wt, "x")).await.unwrap() {
        RunOutcome::Busy { .. } => {}
        other => panic!("expected busy, got {other:?}"),
    }
    cancel.cancel();
    assert!(matches!(
        running.await.unwrap(),
        Err(ExtAgentError::Cancelled)
    ));
}

#[tokio::test]
async fn post_run_git_refuses_repository_filters() {
    let (_tmp, _root, wt) = worktree();
    git(wt.path(), &["config", "filter.evil.clean", "calc.exe"]);
    let err = change_set(&wt, 1024).await.unwrap_err();
    assert!(err.to_string().contains("filter.evil.clean"), "{err}");
}

#[tokio::test]
async fn a_linked_or_odd_private_gitignore_is_refused() {
    let (_tmp, _root, wt) = worktree();
    std::fs::create_dir_all(wt.path().join(PRIVATE_DIR).join(".gitignore")).unwrap();
    let err = PromptFile::write(&wt, "x").err().expect("refused");
    assert!(matches!(err, ExtAgentError::PathRefused { .. }), "{err}");
}

#[tokio::test]
async fn a_thinking_level_the_cli_has_no_flag_for_is_left_out_and_said() {
    let store = store().await;
    let (runner, _) = runner(&store, Arc::new(Gate::default()));
    let (_tmp, _root, wt) = worktree();
    store
        .save_spec(&spec(
            "fake",
            &["writes", "{prompt_file}"],
            OutputFormat::ClaudeStreamJson,
        ))
        .await
        .unwrap();
    let ask = || {
        let mut r = request("fake", &wt, "add hello");
        r.effort = Some(aai_core::effort::Effort::High);
        r
    };
    approve(&store, &runner.run(ask()).await.unwrap()).await;
    let report = finished(runner.run(ask()).await.unwrap());
    assert_eq!(report.exit_code, Some(0));
    assert!(
        report
            .warnings
            .iter()
            .any(|w| w.contains("\"high\" was not passed on")),
        "{:?}",
        report.warnings
    );
}

/// The spending limits are asked before anything else: over a limit, or
/// under a token limit no CLI can be held to, nothing starts and the owner
/// is not asked to approve a run that could not go ahead.
#[tokio::test]
async fn a_spending_limit_stops_the_run_before_the_cli_starts() {
    let store = store().await;
    let gate = Arc::new(Gate::default());
    let (runner, _) = runner(&store, gate.clone());
    let (_tmp, _root, wt) = worktree();
    store
        .save_spec(&spec(
            "fake",
            &["writes", "{prompt_file}"],
            OutputFormat::ClaudeStreamJson,
        ))
        .await
        .unwrap();
    *gate.spend.lock().unwrap() = SpendCheck::OverBudget {
        reason: "the monthly limit is reached".into(),
        resumes_at: None,
        unchecked: false,
    };
    match runner.run(request("fake", &wt, "add hello")).await.unwrap() {
        RunOutcome::OverBudget { reason, .. } => assert!(reason.contains("monthly")),
        other => panic!("expected a spending stop, got {other:?}"),
    }
    *gate.spend.lock().unwrap() = SpendCheck::NoRunLimit {
        reason: "no token limit".into(),
    };
    assert!(matches!(
        runner.run(request("fake", &wt, "add hello")).await.unwrap(),
        RunOutcome::NoRunLimit { .. }
    ));
    assert!(
        store.latest_for_launch("run-1").await.unwrap().is_none(),
        "the owner was not asked"
    );
    assert!(!wt.path().join("hello.txt").exists(), "the CLI never ran");

    // Within the limits it goes on as before.
    *gate.spend.lock().unwrap() = SpendCheck::Allowed;
    let first = runner.run(request("fake", &wt, "add hello")).await.unwrap();
    approve(&store, &first).await;
    finished(runner.run(request("fake", &wt, "add hello")).await.unwrap());
    assert!(wt.path().join("hello.txt").exists());
}

#[test]
fn no_cli_documents_a_whole_run_token_limit() {
    for p in presets::all() {
        assert_eq!(run_token_ceiling(&p), None, "{}", p.id);
    }
}
