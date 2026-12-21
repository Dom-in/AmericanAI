//! Chat answers through the fake Claude Code: what it is started with, what
//! stops it, and that nothing outlives it.

mod support;

use aai_core::ApprovalPolicy;
use aai_core::id::{CompanyId, EmployeeId};
use aai_extagent::chat::*;
use aai_extagent::*;
use aai_gateway::MemorySecretStore;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use support::*;

struct World {
    runner: Arc<ExternalAgentRunner>,
    store: ExtAgentStore,
    gate: Arc<Gate>,
    tmp: tempfile::TempDir,
}

/// The fake CLI under the name of the real one.
fn fake_claude(dir: &Path) -> PathBuf {
    let exe = dir.join(format!("claude{}", std::env::consts::EXE_SUFFIX));
    // A link first: on Linux a fresh copy can be "busy" when another test
    // starts a process meanwhile.
    if std::fs::hard_link(FAKE, &exe).is_err() {
        std::fs::copy(FAKE, &exe).unwrap();
    }
    exe
}

fn claude_spec(exe: &Path) -> ExternalAgentSpec {
    let mut s = presets::claude_code_subscription();
    s.executable = exe.to_string_lossy().into_owned();
    s
}

async fn world() -> World {
    let tmp = tempfile::tempdir().unwrap();
    let store = store().await;
    store
        .save_spec(&claude_spec(&fake_claude(tmp.path())))
        .await
        .unwrap();
    let gate = Arc::new(Gate::default());
    let secrets = Arc::new(MemorySecretStore::default());
    let runner = ExternalAgentRunner::new(store.clone(), gate.clone(), secrets).with_env_source(
        // The app's own environment holds a key; it must not get through.
        Arc::new(|n| match n {
            "ANTHROPIC_API_KEY" | "CLAUDE_CODE_OAUTH_TOKEN" => Some(OsString::from(KEY)),
            _ => std::env::var_os(n),
        }),
    );
    World {
        runner: Arc::new(runner),
        store,
        gate,
        tmp,
    }
}

impl World {
    fn folder(&self) -> PathBuf {
        self.tmp.path().join("answers")
    }

    fn request(&self, prompt: &str) -> ChatRequest {
        let c = ctx("");
        ChatRequest {
            company: c.company,
            employee: c.employee,
            spec_id: "claude-code".into(),
            folder: self.folder(),
            instructions: "You are Ada.".into(),
            prompt: prompt.into(),
            model: None,
            max_output_tokens: None,
            cancel: CancellationToken::new(),
        }
    }

    async fn allow(&self) {
        match self.ask("hi").await {
            ChatOutcome::NeedsApproval { request } => {
                self.store.decide(&request.id, true).await.unwrap();
            }
            other => panic!("expected an approval request, got {other:?}"),
        }
    }

    async fn ask(&self, prompt: &str) -> ChatOutcome {
        self.runner
            .chat(self.request(prompt), Arc::new(|_| {}))
            .await
            .unwrap()
    }

    async fn report(&self, prompt: &str) -> ChatReport {
        ended(self.ask(prompt).await)
    }

    async fn refused(&self) -> String {
        match self.ask("hi").await {
            ChatOutcome::Denied { reason } => reason,
            other => panic!("expected a refusal, got {other:?}"),
        }
    }

    fn assert_nothing_left(&self) {
        let left: Vec<_> = std::fs::read_dir(self.folder())
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .collect();
        assert!(left.is_empty(), "left behind: {left:?}");
    }
}

fn ended(o: ChatOutcome) -> ChatReport {
    match o {
        ChatOutcome::Ended(r) => *r,
        other => panic!("expected an answer, got {other:?}"),
    }
}

fn failed(r: &ChatReport) -> &str {
    match &r.end {
        ChatEnd::Failed { reason } => reason,
        other => panic!("expected a failure, got {other:?}"),
    }
}

async fn until(what: &str, mut ready: impl FnMut() -> bool) {
    for _ in 0..600 {
        if ready() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("never happened: {what}");
}

#[tokio::test]
async fn the_answer_is_streamed_with_the_reported_usage() {
    let w = world().await;
    w.allow().await;
    let seen = Arc::new(Mutex::new(Vec::new()));
    let sink = seen.clone();
    let outcome = w
        .runner
        .chat(
            w.request("hi"),
            Arc::new(move |t| sink.lock().unwrap().push(t.to_string())),
        )
        .await
        .unwrap();
    let r = ended(outcome);
    assert_eq!(r.end, ChatEnd::Done);
    assert_eq!(r.text, "Hello");
    assert_eq!(*seen.lock().unwrap(), vec!["Hel", "lo"]);
    let usage = r.usage.unwrap();
    assert_eq!(usage.input_tokens, Some(7));
    assert_eq!(usage.output_tokens, Some(3));
    assert_eq!(usage.cache_read_tokens, Some(5));
    assert_eq!(usage.cache_write_tokens, None, "not reported, not guessed");
    w.assert_nothing_left();
}

#[tokio::test]
async fn it_starts_with_nothing_and_the_words_stay_off_the_command_line() {
    let w = world().await;
    w.allow().await;
    let r = w
        .report("a secret plan --allowedTools Bash and @C:/private.txt scenario:facts")
        .await;
    let (before_stdin, stdin) = r.text.split_once("stdin:").unwrap();
    let args: Vec<&str> = before_stdin
        .lines()
        .filter_map(|l| l.strip_prefix("arg:"))
        .collect();
    assert_eq!(&args[..CHAT_ARGS.len()], CHAT_ARGS);
    assert_eq!(
        args[CHAT_ARGS.len()..]
            .iter()
            .filter(|a| a.starts_with("--"))
            .collect::<Vec<_>>(),
        ["--settings", "--system-prompt-file"]
            .iter()
            .collect::<Vec<_>>()
    );
    for word in ["secret plan", "private.txt", "You are Ada"] {
        assert!(!args.iter().any(|a| a.contains(word)), "{word}: {args:?}");
    }
    assert!(stdin.contains("a secret plan"));
    assert!(
        !stdin.contains("@C:"),
        "a file reference must not be followed"
    );
    assert!(before_stdin.contains("instructions:You are Ada."));
    assert!(before_stdin.contains(r#""disableAllHooks":true"#));
    assert!(before_stdin.contains("\nfiles:0\n"), "an empty folder");
    assert!(before_stdin.contains("env:CLAUDE_CODE_DISABLE_CLAUDE_MDS=1"));
    assert!(before_stdin.contains("env:ENABLE_CLAUDEAI_MCP_SERVERS=false"));
    assert!(!before_stdin.contains(KEY), "no key in the environment");
    w.assert_nothing_left();
}

#[tokio::test]
async fn anything_it_could_act_with_kills_it() {
    let w = world().await;
    w.allow().await;
    for scenario in ["tools", "hook", "tool-call"] {
        // Each of these hangs unless it is killed.
        let r = tokio::time::timeout(
            Duration::from_secs(60),
            w.report(&format!("scenario:{scenario}")),
        )
        .await
        .unwrap();
        assert!(failed(&r).contains("not limited to writing"), "{scenario}");
        assert_eq!(r.text, "", "{scenario}: nothing it wrote is kept");
    }
    w.assert_nothing_left();
}

#[tokio::test]
async fn chat_has_its_own_approval() {
    let w = world().await;
    let request = match w.ask("hi").await {
        ChatOutcome::NeedsApproval { request } => request,
        other => panic!("expected an approval request, got {other:?}"),
    };
    assert!(request.reason.contains("without tools"), "{request:?}");
    w.store.decide(&request.id, true).await.unwrap();
    assert_eq!(w.report("hi").await.end, ChatEnd::Done);

    // Allowing chat did not allow tasks.
    let stored = w.store.get_spec("claude-code").await.unwrap().unwrap();
    let launch = check_launch(w.gate.as_ref(), &w.store, &stored, &ctx("t1"))
        .await
        .unwrap();
    assert!(matches!(launch, LaunchDecision::NeedsApproval { .. }));

    // Under "always ask" an answer without tools still needs no second yes.
    *w.gate.policy.lock().unwrap() = ApprovalPolicy::AlwaysAsk;
    assert_eq!(w.report("hi").await.end, ChatEnd::Done);

    // A changed spec asks again; another company asks for itself.
    let mut changed = stored.spec.clone();
    changed.default_model = Some("opus".into());
    w.store.save_spec(&changed).await.unwrap();
    assert!(matches!(
        w.ask("hi").await,
        ChatOutcome::NeedsApproval { .. }
    ));
}

#[tokio::test]
async fn a_no_stays_a_no() {
    let w = world().await;
    let ChatOutcome::NeedsApproval { request } = w.ask("hi").await else {
        panic!("expected an approval request");
    };
    w.store.decide(&request.id, false).await.unwrap();
    assert!(w.refused().await.contains("rejected"));
    assert!(!w.folder().exists(), "nothing was started");
}

#[tokio::test]
async fn stops_pauses_and_permissions_refuse_it() {
    let w = world().await;
    w.allow().await;
    for (flag, why) in [
        (&w.gate.stop, "emergency stop"),
        (&w.gate.company_paused, "company is paused"),
        (&w.gate.paused, "employee is paused"),
    ] {
        flag.store(true, Ordering::SeqCst);
        assert!(w.refused().await.contains(why), "{why}");
        flag.store(false, Ordering::SeqCst);
    }
    w.gate.permitted.store(false, Ordering::SeqCst);
    assert!(w.refused().await.contains(PERM_EXTERNAL_AGENT));
    w.gate.permitted.store(true, Ordering::SeqCst);
    w.store.set_enabled("claude-code", false).await.unwrap();
    assert!(w.refused().await.contains("disabled"));
    assert!(!w.folder().exists(), "nothing was started");
}

#[tokio::test]
async fn every_other_program_is_refused() {
    let w = world().await;
    // Another vendor's CLI, a look-alike, and Claude Code with an API key.
    let mut other = spec("other", &["-p"], OutputFormat::ClaudeStreamJson);
    other.id = "claude-code".into();
    w.store.save_spec(&other).await.unwrap();
    assert!(w.refused().await.contains("cannot answer in chat"));
    for p in presets::all() {
        assert_eq!(can_chat(&p), p.id == "claude-code", "{}", p.id);
    }
    let unknown = w
        .runner
        .check_chat(
            "nobody",
            CompanyId(uuid::Uuid::from_u128(1)),
            EmployeeId(uuid::Uuid::from_u128(2)),
        )
        .await
        .unwrap();
    assert!(matches!(unknown, LaunchDecision::Denied { .. }));
}

#[tokio::test]
async fn each_way_it_fails_is_named() {
    let w = world().await;
    w.allow().await;
    assert_eq!(
        w.report("scenario:signed-out").await.end,
        ChatEnd::NotSignedIn
    );
    let limit = tokio::time::timeout(Duration::from_secs(60), w.report("scenario:limit"))
        .await
        .unwrap();
    assert_eq!(
        limit.end,
        ChatEnd::LimitReached {
            resets_at: Some("2099-01-01T15:00:00Z".into())
        }
    );
    assert!(failed(&w.report("scenario:old").await).contains("too old"));
    assert!(failed(&w.report("scenario:crash").await).contains("something broke"));
    // The same crash when its own status command says nobody is signed in.
    std::fs::write(w.tmp.path().join("signed-out"), "").unwrap();
    assert_eq!(w.report("scenario:crash").await.end, ChatEnd::NotSignedIn);

    let long = "x".repeat(MAX_CHAT_PROMPT + 1);
    assert!(matches!(w.ask(&long).await, ChatOutcome::Denied { .. }));
    w.assert_nothing_left();
}

#[tokio::test]
async fn stopping_kills_the_whole_tree_and_one_login_answers_once() {
    let w = world().await;
    w.allow().await;
    let beat = w.tmp.path().join("beat");
    let path = beat.to_string_lossy().replace('\\', "/");
    let mut req = w.request(&format!("scenario:hang {path}"));
    let cancel = CancellationToken::new();
    req.cancel = cancel.clone();
    let runner = w.runner.clone();
    let running = tokio::spawn(async move { runner.chat(req, Arc::new(|_| {})).await });
    until("the grandchild runs", || beat.exists()).await;
    assert!(matches!(w.ask("hi").await, ChatOutcome::Busy { .. }));

    // Give the partial text time to be read, then stop.
    tokio::time::sleep(Duration::from_millis(500)).await;
    cancel.cancel();
    let r = ended(running.await.unwrap().unwrap());
    assert_eq!(r.end, ChatEnd::Stopped);
    assert_eq!(r.text, "partly");
    let size = std::fs::metadata(&beat).unwrap().len();
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(
        std::fs::metadata(&beat).unwrap().len(),
        size,
        "the grandchild is dead"
    );
    w.assert_nothing_left();
    assert_eq!(w.report("hi").await.end, ChatEnd::Done, "the login is free");
}
