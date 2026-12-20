//! Helper apps against a scripted computer, and (on Windows) fake programs
//! run for real. Nothing is installed and nothing asks the network.

use crate::install::human_owner;
use aai_projectkit::ProjectKitError;
use aai_projectkit::helper::*;
use aai_security::Actor;
use aai_tools::CancellationToken;
use async_trait::async_trait;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// What happens when winget installs or upgrades.
#[derive(Clone)]
enum Winget {
    /// Claude Code is there afterwards.
    PutsClaude,
    /// It reports success and changes nothing.
    Nothing,
    Exits(u32),
    /// It runs until it is stopped.
    Hangs,
}

struct Pc {
    /// Program name to its path and `--version` output.
    programs: Mutex<HashMap<String, (PathBuf, String)>>,
    winget: Winget,
    /// `winget show --versions` prints this.
    published: &'static str,
    calls: Mutex<Vec<String>>,
}

impl Pc {
    fn new(programs: &[(&str, &str, &str)], winget: Winget, published: &'static str) -> Arc<Self> {
        let programs = programs
            .iter()
            .map(|(name, path, says)| (name.to_string(), (path.into(), says.to_string())))
            .collect();
        Arc::new(Self {
            programs: Mutex::new(programs),
            winget,
            published,
            calls: Mutex::default(),
        })
    }

    fn installs(&self) -> Vec<String> {
        let calls = self.calls.lock().unwrap();
        calls
            .iter()
            .filter(|c| c.starts_with("install") || c.starts_with("upgrade"))
            .cloned()
            .collect()
    }
}

const WINGET: (&str, &str, &str) = ("winget", "C:/w/winget.exe", "v1.30.320");
const CLAUDE: &str = "C:/Users/a/AppData/Local/Microsoft/WinGet/Links/claude.exe";
const PUBLISHED: &str = "Znaleziono X\nWersja\n-------\n2.1.351\n2.1.350\n";

#[async_trait]
impl HelperHost for Pc {
    fn find(&self, program: &str) -> Option<PathBuf> {
        let programs = self.programs.lock().unwrap();
        programs.get(program).map(|(path, _)| path.clone())
    }

    async fn run(
        &self,
        program: &Path,
        args: Vec<String>,
        _timeout: Duration,
        cancel: &CancellationToken,
    ) -> HostRun {
        let ok = |text: &str| HostRun::Exited {
            code: Some(0),
            text: text.into(),
        };
        self.calls.lock().unwrap().push(args.join(" "));
        if args == ["--version"] {
            let programs = self.programs.lock().unwrap();
            let (_, says) = programs.values().find(|(p, _)| p == program).unwrap();
            return ok(says);
        }
        if args[0] == "show" {
            return ok(self.published);
        }
        match self.winget {
            Winget::PutsClaude => {
                self.programs.lock().unwrap().insert(
                    "claude".into(),
                    (CLAUDE.into(), "2.1.351 (Claude Code)".into()),
                );
                ok("")
            }
            Winget::Nothing => ok("Successfully installed"),
            Winget::Exits(code) => HostRun::Exited {
                code: Some(code.cast_signed()),
                text: "winget said no".into(),
            },
            Winget::Hangs => {
                cancel.cancelled().await;
                HostRun::Cancelled
            }
        }
    }

    async fn refresh_path(&self) {}
}

async fn offer(svc: &HelperService, id: &str) -> HelperOffer {
    svc.view(id).await.unwrap().offer.expect("an offer")
}

/// Click the app's button as the owner.
async fn click(svc: &HelperService, id: &str) -> PendingJob {
    let o = offer(svc, id).await;
    svc.begin(&human_owner().await, id, o.action, &o.consent)
        .await
        .unwrap()
}

#[test]
fn the_list_is_fixed_and_official() {
    for app in HELPER_APPS {
        for url in [app.official_url, app.terms_url] {
            assert!(url.starts_with("https://"), "{url}");
        }
        for action in [HelperAction::Install, HelperAction::Update] {
            let args = app.args(action);
            assert!(args.windows(2).any(|w| w == ["--id", app.package]));
            assert!(args.windows(2).any(|w| w == ["--source", "winget"]));
            // Nothing that weakens winget's own checks or needs admin rights.
            for bad in ["--ignore-security-hash", "--force", "--manifest", "machine"] {
                assert!(!args.iter().any(|a| a == bad), "{} {bad}", app.id);
            }
        }
        assert_ne!(
            app.consent(HelperAction::Install),
            app.consent(HelperAction::Update)
        );
    }
    let codex = helper_app("codex").unwrap().args(HelperAction::Install);
    assert!(
        codex.iter().any(|a| a == "--skip-dependencies"),
        "its dependencies need administrator rights"
    );
}

#[tokio::test]
async fn looking_and_checking_install_nothing() {
    let pc = Pc::new(
        &[WINGET, ("claude", CLAUDE, "2.1.350 (Claude Code)")],
        Winget::Nothing,
        PUBLISHED,
    );
    let svc = HelperService::new(pc.clone());
    let before = svc.view("claude-code").await.unwrap();
    assert_eq!(before.update, UpdateState::Unknown { problem: None });
    assert_eq!(before.offer, None, "installed, and no update is known");

    svc.check_updates().await;
    let after = svc.view("claude-code").await.unwrap();
    let UpdateState::Available { from, to, .. } = &after.update else {
        panic!("{:?}", after.update);
    };
    assert_eq!((from.as_str(), to.as_str()), ("2.1.350", "2.1.351"));
    assert_eq!(after.offer.unwrap().action, HelperAction::Update);
    assert!(pc.installs().is_empty());
}

#[tokio::test]
async fn an_unreadable_answer_stays_unknown() {
    let pc = Pc::new(
        &[WINGET, ("claude", CLAUDE, "2.1.350")],
        Winget::Nothing,
        "something else entirely",
    );
    let svc = HelperService::new(pc);
    svc.check_updates().await;
    let view = svc.view("claude-code").await.unwrap();
    assert!(matches!(
        view.update,
        UpdateState::Unknown { problem: Some(_) }
    ));
    assert_eq!(view.offer, None);
}

#[tokio::test]
async fn only_updates_we_can_do_without_admin_rights_get_a_button() {
    for (program, id, path, says, route) in [
        (
            "claude",
            "claude-code",
            "C:/Users/a/.local/bin/claude.exe",
            "2.1.1 (Claude Code)",
            UpdateRoute::Itself,
        ),
        (
            "git",
            "git",
            "C:/Program Files/Git/cmd/git.exe",
            "git version 1.9.0.windows.1",
            UpdateRoute::NeedsAdmin,
        ),
        (
            "codex",
            "codex",
            "C:/Users/a/AppData/Roaming/npm/codex.cmd",
            "codex-cli 0.1.0",
            UpdateRoute::Elsewhere,
        ),
    ] {
        let pc = Pc::new(&[WINGET, (program, path, says)], Winget::Nothing, PUBLISHED);
        let svc = HelperService::new(pc.clone());
        svc.check_updates().await;
        let view = svc.view(id).await.unwrap();
        assert!(matches!(view.update, UpdateState::Available { .. }), "{id}");
        assert_eq!(view.installed.unwrap().update_route, route, "{id}");
        assert_eq!(view.offer, None, "{id}");
        // Asking for it anyway is refused in Rust.
        let consent = helper_app(id).unwrap().consent(HelperAction::Update);
        let refused = svc
            .begin(&human_owner().await, id, HelperAction::Update, &consent)
            .await;
        assert!(matches!(refused, Err(ProjectKitError::Conflict(_))), "{id}");
        assert!(pc.installs().is_empty());
    }
}

#[tokio::test]
async fn it_runs_once_the_owner_agreed_to_this_very_command() {
    let pc = Pc::new(&[WINGET], Winget::PutsClaude, PUBLISHED);
    let svc = HelperService::new(pc.clone());
    let o = offer(&svc, "claude-code").await;
    let codex = offer(&svc, "codex").await;
    let owner = human_owner().await;

    let refused = svc
        .begin(&Actor::System, "claude-code", o.action, &o.consent)
        .await;
    assert!(matches!(refused, Err(ProjectKitError::NotAuthorised(_))));
    for consent in ["", "yes", codex.consent.as_str()] {
        let refused = svc.begin(&owner, "claude-code", o.action, consent).await;
        assert!(matches!(refused, Err(ProjectKitError::NotAuthorised(_))));
    }
    let refused = svc.begin(&owner, "evil", o.action, &o.consent).await;
    assert!(matches!(refused, Err(ProjectKitError::NotFound(_))));

    let pending = click(&svc, "claude-code").await;
    assert!(pc.installs().is_empty(), "nothing has run yet");
    let done = svc.run(pending).await;
    assert_eq!(done.state, HelperJobState::Done);
    assert_eq!(done.version.as_deref(), Some("2.1.351"));
    assert_eq!(pc.installs().len(), 1);
    assert_eq!(format!("winget {}", pc.installs()[0]), o.command);
    assert_eq!(svc.job("claude-code").unwrap(), Some(done));
    assert!(svc.view("codex").await.unwrap().offer.is_some(), "free");
}

#[tokio::test]
async fn success_is_only_claimed_when_the_program_works() {
    let svc = HelperService::new(Pc::new(&[WINGET], Winget::Nothing, ""));
    let done = svc.run(click(&svc, "codex").await).await;
    assert_eq!(done.state, HelperJobState::Failed);
    assert_eq!(done.failure, Some(HelperFailure::NotWorking));

    let pc = Pc::new(
        &[WINGET, ("claude", CLAUDE, "2.1.350")],
        Winget::Nothing,
        PUBLISHED,
    );
    let svc = HelperService::new(pc);
    svc.check_updates().await;
    let done = svc.run(click(&svc, "claude-code").await).await;
    assert_eq!(done.failure, Some(HelperFailure::VersionUnchanged));
}

#[tokio::test]
async fn winget_failures_are_named() {
    for (code, why) in [
        (0x8A15_0011, HelperFailure::ChecksumMismatch),
        (0x8A15_0101, HelperFailure::InUse),
        (0x8A15_010C, HelperFailure::DeclinedInInstaller),
        (1, HelperFailure::Other),
    ] {
        let svc = HelperService::new(Pc::new(&[WINGET], Winget::Exits(code), ""));
        let done = svc.run(click(&svc, "git").await).await;
        assert_eq!(done.state, HelperJobState::Failed);
        assert_eq!(done.failure, Some(why));
        assert!(done.details.unwrap().contains("winget said no"));
    }
}

#[tokio::test]
async fn one_at_a_time_and_it_can_be_stopped() {
    let svc = HelperService::new(Pc::new(&[WINGET], Winget::Hangs, ""));
    let codex = offer(&svc, "codex").await;
    let pending = click(&svc, "git").await;
    let id = pending.job().id;
    let running = tokio::spawn({
        let svc = svc.clone();
        async move { svc.run(pending).await }
    });

    assert_eq!(svc.view("codex").await.unwrap().offer, None);
    let second = svc
        .begin(&human_owner().await, "codex", codex.action, &codex.consent)
        .await;
    assert!(matches!(second, Err(ProjectKitError::Conflict(_))));
    assert!(svc.cancel(uuid::Uuid::now_v7()).is_err(), "another id");

    svc.cancel(id).unwrap();
    assert_eq!(running.await.unwrap().state, HelperJobState::Cancelled);
    assert!(svc.cancel(id).is_err(), "it has ended");

    // Dropped before it ran (its audit entry was refused): free again.
    drop(click(&svc, "git").await);
    let job = svc.job("git").unwrap().unwrap();
    assert_eq!(job.state, HelperJobState::Cancelled);

    // The emergency stop.
    let pending = click(&svc, "git").await;
    svc.stop_all();
    assert_eq!(svc.run(pending).await.state, HelperJobState::Cancelled);
}

#[tokio::test]
async fn without_winget_nothing_is_offered() {
    let svc = HelperService::new(Pc::new(&[], Winget::Nothing, ""));
    let view = svc.view("git").await.unwrap();
    assert!(!view.winget_available);
    assert_eq!(view.offer, None);
}

/// Real processes: `.cmd` files standing in for winget and Claude Code.
#[cfg(windows)]
mod processes {
    use super::*;

    struct Folder(PathBuf);

    #[async_trait]
    impl HelperHost for Folder {
        fn find(&self, program: &str) -> Option<PathBuf> {
            let p = self.0.join(format!("{program}.cmd"));
            p.is_file().then_some(p)
        }
        async fn refresh_path(&self) {}
    }

    #[tokio::test]
    async fn a_fake_winget_is_run_with_exactly_the_shown_arguments() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        std::fs::write(
            d.join("winget.cmd"),
            "@echo off\r\necho %*> \"%~dp0args.txt\"\r\necho @echo 2.1.351> \"%~dp0claude.cmd\"\r\n",
        )
        .unwrap();
        let svc = HelperService::new(Arc::new(Folder(d.to_path_buf())));
        let o = offer(&svc, "claude-code").await;
        let done = svc.run(click(&svc, "claude-code").await).await;
        assert_eq!(done.state, HelperJobState::Done, "{done:?}");
        assert_eq!(done.version.as_deref(), Some("2.1.351"));
        let args = std::fs::read_to_string(d.join("args.txt")).unwrap();
        assert_eq!(
            format!("winget {}", args.trim().replace('"', "")),
            o.command
        );
    }

    #[tokio::test]
    async fn stopping_ends_the_process() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        std::fs::write(
            d.join("winget.cmd"),
            "@echo off\r\necho x> \"%~dp0started\"\r\nping -n 60 127.0.0.1 > nul\r\necho x> \"%~dp0finished\"\r\n",
        )
        .unwrap();
        let svc = HelperService::new(Arc::new(Folder(d.to_path_buf())));
        let pending = click(&svc, "git").await;
        let id = pending.job().id;
        let running = tokio::spawn({
            let svc = svc.clone();
            async move { svc.run(pending).await }
        });
        while !d.join("started").exists() {
            assert!(!running.is_finished(), "it ended before it started");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        svc.cancel(id).unwrap();
        assert_eq!(running.await.unwrap().state, HelperJobState::Cancelled);
        assert!(!d.join("finished").exists());
    }
}

/// The real winget of this computer, reading only. Run by hand:
/// `cargo test -p aai-projectkit --test it real_winget -- --ignored`.
#[tokio::test]
#[ignore = "asks the network through the real winget"]
async fn real_winget_says_which_versions_are_published() {
    struct Real;
    #[async_trait]
    impl HelperHost for Real {
        async fn refresh_path(&self) {}
    }
    for view in HelperService::new(Arc::new(Real)).check_updates().await {
        println!("{}: {:?}\n  {:?}", view.id, view.installed, view.update);
        if view.installed.is_some() {
            assert!(!matches!(view.update, UpdateState::Unknown { .. }));
        }
    }
}
