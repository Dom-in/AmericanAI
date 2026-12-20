//! Signing in through a vendor's own CLI, with the fake CLI standing in for
//! Claude Code and Antigravity. No real account is touched.

#[path = "support/log_capture.rs"]
mod log_capture;
mod support;

use aai_extagent::signin::*;
use aai_extagent::{ExternalAgentSpec, presets};
use aai_security::HumanActor;
use log_capture::LogCapture;
use std::path::PathBuf;
use std::time::{Duration, Instant};

const PRIVATE: [&str; 2] = ["private-person@example.com", "fake-oauth-0123456789"];

/// The fake CLI in a folder of its own, behaving as `mode` says.
struct FakeCli {
    dir: tempfile::TempDir,
    exe: PathBuf,
    spec: ExternalAgentSpec,
}

impl FakeCli {
    fn new(preset: ExternalAgentSpec, mode: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join(format!(
            "{}{}",
            preset.executable,
            std::env::consts::EXE_SUFFIX
        ));
        std::fs::copy(support::FAKE, &exe).unwrap();
        let mut spec = preset;
        spec.executable = exe.to_str().unwrap().into();
        spec.custom_cli_acknowledged = true;
        let cli = Self { dir, exe, spec };
        cli.mode(mode);
        cli
    }
    fn claude(mode: &str) -> Self {
        Self::new(presets::claude_code_subscription(), mode)
    }
    fn mode(&self, mode: &str) {
        std::fs::write(self.dir.path().join("mode"), mode).unwrap();
    }
    fn kept_login(&self) -> bool {
        self.dir.path().join("signed-in").exists()
    }
    /// A running program cannot be deleted on Windows.
    fn assert_not_running(&self) {
        if cfg!(windows) {
            std::fs::remove_file(&self.exe).unwrap();
        }
    }
}

fn claude() -> &'static SignInProfile {
    profile_for("claude-code").unwrap()
}

async fn owner() -> HumanActor {
    let security = aai_security::SecurityService::new(
        aai_storage::Db::open_in_memory().await.unwrap(),
        aai_core::EventBus::new(16),
        std::sync::Arc::new(aai_security::MemoryKeyProvider::new()),
    );
    let authority = security.take_session_authority().unwrap();
    authority.bootstrap_owner("Owner", None).await.unwrap();
    let (session, _) = authority.start_unlocked_session().await.unwrap();
    session.actor().human().unwrap().clone()
}

/// A local server standing in for the vendor's.
struct Net(std::net::TcpListener);

impl Net {
    fn new() -> Self {
        Self(std::net::TcpListener::bind("127.0.0.1:0").unwrap())
    }
    fn options(&self) -> SignInOptions {
        SignInOptions {
            via: SignInVia::Browser,
            time_limit: Duration::from_secs(60),
            status_every: Duration::from_millis(300),
            reach: Some(("127.0.0.1".into(), self.0.local_addr().unwrap().port())),
            reach_limit: Duration::from_secs(5),
        }
    }
}

async fn run(cli: &FakeCli, opts: &SignInOptions, control: &SignInControl) -> SignInEnd {
    let owner = owner().await;
    sign_in(&cli.spec, claude(), &owner, false, opts, control)
        .await
        .unwrap()
}

#[tokio::test]
async fn signing_in_and_out_works_without_a_window_and_leaks_nothing() {
    let log = LogCapture::default();
    let _guard = log.start();
    tracing::info!("capture works");
    let (cli, net) = (FakeCli::claude("ok"), Net::new());
    assert_eq!(
        account_state(&cli.spec, claude()).await.unwrap(),
        AccountState::SignedOut
    );
    // The fake gives up when its input ends, so reaching "signed in" shows
    // that the input stays open.
    let end = run(&cli, &net.options(), &SignInControl::default()).await;
    assert_eq!(end, SignInEnd::SignedIn);
    let state = account_state(&cli.spec, claude()).await.unwrap();
    assert!(matches!(
        state,
        AccountState::SignedIn {
            billing: Billing::Plan,
            ends_at: Some(_)
        }
    ));
    let owner = owner().await;
    let answer = serde_json::to_string(&state).unwrap();
    cli.mode("stuck");
    let refused = sign_out(&cli.spec, claude(), &owner).await.unwrap_err();
    assert!(cli.kept_login());
    cli.mode("ok");
    assert_eq!(
        sign_out(&cli.spec, claude(), &owner).await.unwrap(),
        AccountState::SignedOut
    );
    assert!(!cli.kept_login());
    let all = format!("{}{answer}{refused}{refused:?}", log.text());
    assert!(all.contains("capture works"));
    for secret in PRIVATE {
        assert!(!all.contains(secret), "{secret} in {all}");
    }
}

#[tokio::test]
async fn a_login_that_stays_open_is_noticed_through_the_status() {
    let (cli, net) = (FakeCli::claude("stays-open"), Net::new());
    let started = Instant::now();
    let end = run(&cli, &net.options(), &SignInControl::default()).await;
    assert_eq!(end, SignInEnd::SignedIn);
    assert!(started.elapsed() < Duration::from_secs(50));
    cli.assert_not_running();
}

#[tokio::test]
async fn cancel_the_emergency_stop_and_the_time_limit_end_the_program() {
    let net = Net::new();
    for (halt, expected) in [(false, SignInEnd::Cancelled), (true, SignInEnd::Stopped)] {
        let cli = FakeCli::claude("waits");
        let control = SignInControl::default();
        let token = if halt {
            control.halt.clone()
        } else {
            control.cancel.clone()
        };
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(800)).await;
            token.cancel();
        });
        assert_eq!(run(&cli, &net.options(), &control).await, expected);
    }
    let cli = FakeCli::claude("waits");
    let mut opts = net.options();
    opts.time_limit = Duration::from_millis(800);
    assert_eq!(
        run(&cli, &opts, &SignInControl::default()).await,
        SignInEnd::TimedOut
    );
    cli.assert_not_running();
}

#[tokio::test]
async fn giving_up_and_being_offline_are_told_apart() {
    let (cli, net) = (FakeCli::claude("gives-up"), Net::new());
    let opts = net.options();
    assert_eq!(
        run(&cli, &opts, &SignInControl::default()).await,
        SignInEnd::NotFinished
    );
    drop(net);
    assert_eq!(
        run(&cli, &opts, &SignInControl::default()).await,
        SignInEnd::Offline
    );
}

#[tokio::test]
async fn strange_status_output_is_never_taken_for_signed_in() {
    let (cli, net) = (FakeCli::claude("strange"), Net::new());
    assert_eq!(
        run(&cli, &net.options(), &SignInControl::default()).await,
        SignInEnd::Unconfirmed
    );
    assert_eq!(
        account_state(&cli.spec, claude()).await.unwrap(),
        AccountState::Unknown
    );
}

#[tokio::test]
async fn an_existing_login_is_left_alone_and_a_key_is_not_the_account() {
    let net = Net::new();
    // Its login command would fail, so "signed in" means it was not run.
    let cli = FakeCli::claude("gives-up");
    std::fs::write(cli.dir.path().join("signed-in"), "yes").unwrap();
    assert_eq!(
        run(&cli, &net.options(), &SignInControl::default()).await,
        SignInEnd::SignedIn
    );
    let cli = FakeCli::claude("api-key");
    assert_eq!(
        account_state(&cli.spec, claude()).await.unwrap(),
        AccountState::SignedIn {
            billing: Billing::ApiKey,
            ends_at: None
        }
    );
}

#[tokio::test]
async fn the_emergency_stop_vendor_terms_and_a_missing_app_are_respected() {
    let net = Net::new();
    let owner = owner().await;
    let mut cli = FakeCli::claude("ok");
    let control = SignInControl::default();
    let opts = net.options();
    assert!(
        sign_in(&cli.spec, claude(), &owner, true, &opts, &control)
            .await
            .is_err(),
        "emergency stop"
    );
    cli.spec.auth.vendor_login = aai_extagent::Allowance::NotAllowed {
        reason: "the vendor says no".into(),
    };
    assert!(
        sign_in(&cli.spec, claude(), &owner, false, &opts, &control)
            .await
            .is_err(),
        "vendor terms"
    );
    assert!(!cli.kept_login());
    let gone = cli.dir.path().join("not-here").join("claude.exe");
    cli.spec.executable = gone.to_str().unwrap().into();
    assert_eq!(
        account_state(&cli.spec, claude()).await.unwrap(),
        AccountState::NotInstalled
    );
}

#[tokio::test]
async fn antigravity_answers_with_its_exit_code() {
    let (cli, net) = (FakeCli::new(presets::antigravity(), "ok"), Net::new());
    let profile = profile_for("antigravity").unwrap();
    let owner = owner().await;
    let control = SignInControl::default();
    let end = sign_in(&cli.spec, profile, &owner, false, &net.options(), &control)
        .await
        .unwrap();
    assert_eq!(end, SignInEnd::SignedIn);
    assert_eq!(
        sign_out(&cli.spec, profile, &owner).await.unwrap(),
        AccountState::SignedOut
    );
}
