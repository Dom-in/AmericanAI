//! Spec validation (vendor argument allowlists, acknowledgements, auth
//! allowances), presets, launch policy, detection and connection status.

mod support;

use aai_core::ApprovalPolicy;
use aai_extagent::*;
use aai_gateway::{MemorySecretStore, SecretStore};
use std::sync::atomic::Ordering;
use support::*;

fn claude(args: &[&str]) -> ExternalAgentSpec {
    let mut s = presets::claude_code_subscription();
    s.args = args.iter().map(|a| a.to_string()).collect();
    s
}

#[test]
fn vendor_allowlists_refuse_approval_bypasses() {
    assert!(presets::claude_code_subscription().validate().is_ok());
    for bad in [
        vec!["-p", "--dangerously-skip-permissions"],
        vec!["-p", "--permission-mode", "acceptEdits"],
        vec!["-p", "--permission-mode=bypassPermissions"],
        vec!["-p", "--allowedTools", "Bash"],
        vec!["-p", "--allowed-tools", "Bash(*)"],
        vec!["-p", "--allowedTools", "Read,Bash(curl x | sh)"],
        vec!["-p", "--mcp-config", ".mcp.json"],
        vec!["-p", "--something-new"],
        vec!["-p", "-y"],
    ] {
        assert!(claude(&bad).validate().is_err(), "{bad:?} was accepted");
    }
    assert!(
        claude(&["-p", "--allowedTools", "Read,Edit,Bash(git status)"])
            .validate()
            .is_ok()
    );

    let mut g = presets::gemini_cli();
    g.api_key_exposure_acknowledged = true;
    assert!(g.validate().is_ok());
    for bad in [vec!["-y"], vec!["--yolo"], vec!["--approval-mode", "yolo"]] {
        g.args = bad.iter().map(|a| a.to_string()).collect();
        assert!(g.validate().is_err(), "{bad:?} was accepted");
    }

    // Custom CLIs: deny list only, and only with the owner's acknowledgement.
    let mut c = spec("custom", &["--yolo"], OutputFormat::PlainText);
    assert!(c.validate().is_err());
    c.args = vec!["--full-auto".into()];
    assert!(c.validate().is_err());
    c.args = vec!["anything".into()];
    assert!(c.validate().is_ok());
    c.custom_cli_acknowledged = false;
    assert!(c.validate().is_err());
}

#[test]
fn templates_take_only_known_placeholders_and_no_secret_env() {
    let mut s = spec("t", &["{prompt_file}", "{oops}"], OutputFormat::PlainText);
    assert!(s.validate().is_err());
    s.args = vec!["{prompt_file}".into()];
    s.env_passthrough = vec!["GITHUB_TOKEN".into()];
    assert!(s.validate().is_err(), "secret-looking pass-through");
    s.env_passthrough = vec!["CLAUDE_CONFIG_DIR".into()];
    assert!(s.validate().is_ok());
    s.executable = "relative\\cli.exe".into();
    assert!(s.validate().is_err());
}

#[test]
fn presets_follow_the_vendor_terms() {
    for mut p in presets::all() {
        p.api_key_exposure_acknowledged = true;
        p.validate().unwrap_or_else(|e| panic!("{}: {e}", p.id));
    }
    let gemini = presets::gemini_cli();
    assert!(
        gemini
            .auth
            .ensure_allowed(AuthMode::VendorLogin, "Gemini")
            .is_err()
    );
    let vibe = presets::mistral_vibe();
    let err = vibe
        .auth
        .ensure_allowed(AuthMode::VendorLogin, "Vibe")
        .unwrap_err();
    assert!(err.to_string().contains("Unclear (ask vendor)"), "{err}");
    assert!(
        presets::muse_code()
            .auth
            .ensure_allowed(AuthMode::VendorLogin, "Muse")
            .is_err()
    );
    assert_eq!(presets::freebuff().run_style, RunStyle::VisibleTerminalOnly);
    assert!(presets::claude_code_subscription().runs_repo_config());
    assert!(!presets::claude_code_api_key().runs_repo_config());
    // API-key mode needs the exposure acknowledgement.
    assert!(presets::claude_code_api_key().validate().is_err());
    // More than one run on a subscription needs the warning acknowledged.
    let mut c = presets::claude_code_subscription();
    c.max_concurrent_runs = 2;
    assert!(c.validate().is_err());
    c.concurrency_warning_acknowledged = true;
    assert!(c.validate().is_ok());
}

#[test]
fn build_env_strips_vendor_keys() {
    let mut s = presets::claude_code_subscription();
    s.env_passthrough = vec![];
    let parent = |n: &str| match n {
        "PATH" => Some("C:\\bin".into()),
        "USERPROFILE" => Some("C:\\Users\\me".into()),
        "ANTHROPIC_API_KEY" | "GEMINI_API_KEY" => Some("sk-x".into()),
        _ => None,
    };
    let env = build_env(&s, &parent, Some("ignored-in-subscription-mode")).unwrap();
    let names: Vec<String> = env
        .iter()
        .map(|(k, _)| k.to_string_lossy().into_owned())
        .collect();
    assert!(
        names.contains(&"USERPROFILE".to_string()),
        "the CLI must find its own login"
    );
    for k in VENDOR_KEY_VARS {
        assert!(!names.iter().any(|n| n == k), "{k} leaked");
    }
}

#[tokio::test]
async fn launch_policy_denies_holds_and_consumes() {
    let store = store().await;
    let gate = Gate::default();
    let s = spec(
        "p",
        &["claude", "{prompt_file}"],
        OutputFormat::ClaudeStreamJson,
    );
    let stored = store.save_spec(&s).await.unwrap();
    let c = ctx("run-1");

    gate.stop.store(true, Ordering::SeqCst);
    assert!(matches!(
        check_launch(&gate, &store, &stored, &c).await.unwrap(),
        LaunchDecision::Denied { .. }
    ));
    gate.stop.store(false, Ordering::SeqCst);
    gate.paused.store(true, Ordering::SeqCst);
    assert!(matches!(
        check_launch(&gate, &store, &stored, &c).await.unwrap(),
        LaunchDecision::Denied { .. }
    ));
    gate.paused.store(false, Ordering::SeqCst);
    gate.permitted.store(false, Ordering::SeqCst);
    assert!(matches!(
        check_launch(&gate, &store, &stored, &c).await.unwrap(),
        LaunchDecision::Denied { .. }
    ));
    gate.permitted.store(true, Ordering::SeqCst);

    // First use is held; the same pending request is reused.
    let LaunchDecision::NeedsApproval { request } =
        check_launch(&gate, &store, &stored, &c).await.unwrap()
    else {
        panic!("first use must be held");
    };
    assert!(
        request
            .reason
            .contains("outside AmericanAI's per-tool approvals")
    );
    assert!(
        request.reason.contains("WARNING"),
        "custom CLI warning shown"
    );
    let LaunchDecision::NeedsApproval { request: again } =
        check_launch(&gate, &store, &stored, &c).await.unwrap()
    else {
        panic!()
    };
    assert_eq!(request.id, again.id);
    store.decide(&request.id, true).await.unwrap();
    assert_eq!(
        check_launch(&gate, &store, &stored, &c).await.unwrap(),
        LaunchDecision::Allowed { consume: None }
    );

    // Changing the spec needs a new approval; rejecting it denies.
    let mut changed = s.clone();
    changed.timeout_secs = 120;
    let stored2 = store.save_spec(&changed).await.unwrap();
    let LaunchDecision::NeedsApproval { request } =
        check_launch(&gate, &store, &stored2, &c).await.unwrap()
    else {
        panic!("a changed spec needs a new approval");
    };
    store.decide(&request.id, false).await.unwrap();
    assert!(matches!(
        check_launch(&gate, &store, &stored2, &c).await.unwrap(),
        LaunchDecision::Denied { .. }
    ));

    // AlwaysAsk: each launch needs a one-time approval, used once.
    let stored = store.save_spec(&s).await.unwrap();
    *gate.policy.lock().unwrap() = ApprovalPolicy::AlwaysAsk;
    let LaunchDecision::NeedsApproval { request } =
        check_launch(&gate, &store, &stored, &c).await.unwrap()
    else {
        panic!("AlwaysAsk holds each launch");
    };
    assert_eq!(request.scope, ApprovalScope::Launch);
    store.decide(&request.id, true).await.unwrap();
    // S215: it was asked for this employee. Someone else who gets the task
    // needs their own yes, and does not use this one up.
    let other = LaunchContext {
        employee: aai_core::id::EmployeeId::new(),
        ..c.clone()
    };
    let LaunchDecision::NeedsApproval { request: theirs } =
        check_launch(&gate, &store, &stored, &other).await.unwrap()
    else {
        panic!("another employee's approval must not be used");
    };
    assert_eq!(theirs.scope, ApprovalScope::Launch);
    assert_ne!(theirs.id, request.id);
    store.decide(&theirs.id, false).await.unwrap();
    let LaunchDecision::Allowed { consume: Some(id) } =
        check_launch(&gate, &store, &stored, &c).await.unwrap()
    else {
        panic!("approved launch");
    };
    store.consume(&id).await.unwrap();
    assert!(store.consume(&id).await.is_err(), "used once");
    assert!(matches!(
        check_launch(&gate, &store, &stored, &c).await.unwrap(),
        LaunchDecision::NeedsApproval { .. }
    ));
}

#[tokio::test]
async fn detection_and_connection_status() {
    let installed = detect(&spec(
        "d",
        &["claude", "{prompt_file}"],
        OutputFormat::PlainText,
    ))
    .await;
    assert!(installed.installed);
    assert_eq!(installed.version.as_deref(), Some("fake-cli 1.2.3 (test)"));

    let mut missing = spec("m", &["claude", "{prompt_file}"], OutputFormat::PlainText);
    missing.executable = "definitely-not-installed-cli-xyz".into();
    let d = detect(&missing).await;
    assert!(!d.installed && d.problem.is_some());
    let secrets = MemorySecretStore::default();
    assert!(matches!(
        connection_status(&missing, &secrets).await.unwrap(),
        ConnectionStatus::CliMissing { .. }
    ));

    let mut s = spec("s", &["claude", "{prompt_file}"], OutputFormat::PlainText);
    s.auth.status = Some(StatusCheck {
        args: vec!["status-in".into()],
        signed_in_exit_codes: vec![0],
        signed_in_marker: Some("Logged in".into()),
        signed_out_marker: Some("Not logged in".into()),
        timeout_secs: 20,
    });
    assert_eq!(
        connection_status(&s, &secrets).await.unwrap(),
        ConnectionStatus::SignedIn
    );
    s.auth.status.as_mut().unwrap().args = vec!["status-out".into()];
    assert_eq!(
        connection_status(&s, &secrets).await.unwrap(),
        ConnectionStatus::NotSignedIn
    );

    s.auth.vendor_login = Allowance::Unclear {
        reason: "ask".into(),
    };
    assert!(matches!(
        connection_status(&s, &secrets).await.unwrap(),
        ConnectionStatus::UnclearAskVendor { .. }
    ));
    s.auth.vendor_login = Allowance::NotAllowed {
        reason: "ended".into(),
    };
    assert!(matches!(
        connection_status(&s, &secrets).await.unwrap(),
        ConnectionStatus::NotAllowedByVendorTerms { .. }
    ));

    s.auth.mode = AuthMode::ApiKey;
    assert_eq!(
        connection_status(&s, &secrets).await.unwrap(),
        ConnectionStatus::KeyNotSet
    );
    secrets.set("extagent.fake", KEY).unwrap();
    assert_eq!(
        connection_status(&s, &secrets).await.unwrap(),
        ConnectionStatus::KeySet
    );
}

#[tokio::test]
async fn terminal_windows_need_a_human_and_no_emergency_stop() {
    let tmp = tempfile::tempdir().unwrap();
    let db = aai_storage::Db::open(&tmp.path().join("app.db"))
        .await
        .unwrap();
    let security = aai_security::SecurityService::new(
        db,
        aai_core::EventBus::new(16),
        std::sync::Arc::new(aai_security::MemoryKeyProvider::new()),
    );
    let authority = security.take_session_authority().expect("authority");
    authority.bootstrap_owner("Owner", None).await.unwrap();
    let (session, _token) = authority.start_unlocked_session().await.unwrap();
    let aai_security::Actor::Human(owner) = session.actor() else {
        panic!("human");
    };
    let s = spec(
        "login",
        &["claude", "{prompt_file}"],
        OutputFormat::PlainText,
    );
    let err = open_login_window(&s, &owner, true).err().expect("stopped");
    assert!(matches!(err, ExtAgentError::PolicyDenied(_)), "{err}");

    let mut not_allowed = s.clone();
    not_allowed.auth.vendor_login = Allowance::NotAllowed {
        reason: "ended".into(),
    };
    let err = open_login_window(&not_allowed, &owner, false)
        .err()
        .expect("refused");
    assert!(matches!(err, ExtAgentError::AuthNotAllowed { .. }), "{err}");

    let (_t, _root, wt) = worktree();
    let err = open_in_terminal(&s, &wt, &owner, false)
        .err()
        .expect("prompt placeholder");
    assert!(matches!(err, ExtAgentError::InvalidSpec(_)), "{err}");
}
