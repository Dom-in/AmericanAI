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
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// What happens when winget installs or upgrades.
#[derive(Clone)]
enum Winget {
    /// Claude Code is there afterwards.
    PutsClaude,
    /// The program reports this version afterwards.
    Updates(&'static str, &'static str),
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
    /// The `--scope` in which `winget list` finds the packages.
    known_as: Option<&'static str>,
    calls: Mutex<Vec<String>>,
    /// AmericanAI was started as administrator.
    elevated: AtomicBool,
    /// How many looks still see an installer; the last one updates Git.
    installer_looks: AtomicU32,
}

impl Pc {
    fn new(programs: &[(&str, &str, &str)], winget: Winget, published: &'static str) -> Arc<Self> {
        Self::known(programs, winget, published, None)
    }

    fn known(
        programs: &[(&str, &str, &str)],
        winget: Winget,
        published: &'static str,
        known_as: Option<&'static str>,
    ) -> Arc<Self> {
        let programs = programs
            .iter()
            .map(|(name, path, says)| (name.to_string(), (path.into(), says.to_string())))
            .collect();
        Arc::new(Self {
            programs: Mutex::new(programs),
            winget,
            published,
            known_as,
            calls: Mutex::default(),
            elevated: AtomicBool::default(),
            installer_looks: AtomicU32::default(),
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
        if args == ["--version"] || args == ["--list-sdks"] {
            let programs = self.programs.lock().unwrap();
            let (_, says) = programs.values().find(|(p, _)| p == program).unwrap();
            return ok(says);
        }
        if args[0] == "show" {
            return ok(self.published);
        }
        if args[0] == "list" {
            let scope = args.iter().skip_while(|a| *a != "--scope").nth(1);
            return HostRun::Exited {
                code: Some(if scope.map(String::as_str) == self.known_as {
                    0
                } else {
                    0x8A15_0014_u32.cast_signed()
                }),
                text: String::new(),
            };
        }
        match self.winget {
            Winget::Updates(program, says) => {
                let mut programs = self.programs.lock().unwrap();
                programs.get_mut(program).unwrap().1 = says.into();
                ok("")
            }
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

    // Not the real answer: GitHub's computers run tests as administrator.
    fn elevated(&self) -> bool {
        self.elevated.load(Ordering::SeqCst)
    }

    fn installer_running(&self, _package: &str) -> bool {
        let left = self.installer_looks.load(Ordering::SeqCst);
        if left == 1 {
            // The installer ends, and Git is new.
            let mut programs = self.programs.lock().unwrap();
            if let Some(git) = programs.get_mut("git") {
                git.1 = "git version 2.56.1.windows.2".into();
            }
        }
        self.installer_looks
            .store(left.saturating_sub(1), Ordering::SeqCst);
        left > 0
    }

    fn unseen_installer_wait(&self) -> Duration {
        Duration::from_millis(600)
    }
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
            for scope in [Scope::User, Scope::Everyone] {
                let args = app.args(action, scope);
                assert!(args.windows(2).any(|w| w == ["--id", app.package]));
                assert!(args.windows(2).any(|w| w == ["--source", "winget"]));
                // Nothing that weakens winget's own checks, passes something
                // on to the installer or updates more than this package.
                for bad in [
                    "--ignore-security-hash",
                    "--force",
                    "--manifest",
                    "--override",
                    "--custom",
                    "--all",
                    "--allow-reboot",
                ] {
                    assert!(!args.iter().any(|a| a == bad), "{} {bad}", app.id);
                }
                // `--silent` would keep Windows from asking the owner.
                let everyone = scope == Scope::Everyone;
                assert_eq!(args.iter().any(|a| a == "machine"), everyone);
                assert_eq!(args.iter().any(|a| a == "--silent"), !everyone);
            }
        }
        let consents: std::collections::HashSet<_> = [
            (HelperAction::Install, Scope::User),
            (HelperAction::Update, Scope::User),
            (HelperAction::Update, Scope::Everyone),
        ]
        .map(|(a, s)| app.consent(a, s))
        .into();
        assert_eq!(consents.len(), 3, "each agreement is its own");
    }
    let codex = helper_app("codex")
        .unwrap()
        .args(HelperAction::Install, Scope::User);
    assert!(
        codex.iter().any(|a| a == "--skip-dependencies"),
        "its dependencies need administrator rights"
    );
}

#[test]
fn every_install_recipe_is_in_the_list_once() {
    use aai_projectkit::install::RECIPES;
    for r in RECIPES {
        let app = helper_app(r.prereq_id).expect(r.id);
        assert_eq!((app.package, app.publisher), (r.package, r.publisher));
        assert_eq!(app.official_url, r.fallback_url);
    }
    let packages: std::collections::HashSet<_> = HELPER_APPS.iter().map(|a| a.package).collect();
    assert_eq!(packages.len(), HELPER_APPS.len());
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
async fn copies_winget_cannot_update_get_no_button() {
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
        for scope in [Scope::User, Scope::Everyone] {
            let consent = helper_app(id).unwrap().consent(HelperAction::Update, scope);
            let refused = svc
                .begin(&human_owner().await, id, HelperAction::Update, &consent)
                .await;
            assert!(matches!(refused, Err(ProjectKitError::Conflict(_))), "{id}");
        }
        assert!(pc.installs().is_empty());
    }
}

const GIT_FOR_ALL: (&str, &str, &str) = (
    "git",
    "C:/Program Files/Git/cmd/git.exe",
    "git version 2.55.0.windows.1",
);
const GIT_PUBLISHED: &str = "Found Git\nVersion\n-------\n2.56.1.2\n";

#[tokio::test]
async fn a_program_installed_for_everyone_is_updated_and_windows_asks() {
    let pc = Pc::known(
        &[WINGET, GIT_FOR_ALL],
        Winget::Updates("git", "git version 2.56.1.windows.2"),
        GIT_PUBLISHED,
        Some("machine"),
    );
    let svc = HelperService::new(pc.clone());
    svc.check_updates().await;
    let view = svc.view("git").await.unwrap();
    assert_eq!(
        view.installed.unwrap().update_route,
        UpdateRoute::HereAskingWindows
    );
    let o = view.offer.unwrap();
    assert_eq!((o.action, o.scope), (HelperAction::Update, Scope::Everyone));

    // Agreeing to the update of a user's own copy is not agreeing to this.
    let other = helper_app("git")
        .unwrap()
        .consent(HelperAction::Update, Scope::User);
    let refused = svc
        .begin(&human_owner().await, "git", HelperAction::Update, &other)
        .await;
    assert!(matches!(refused, Err(ProjectKitError::Conflict(_))));

    assert_eq!(svc.updating(), None);
    let pending = click(&svc, "git").await;
    assert_eq!(svc.updating(), Some("Git"));
    let done = svc.run(pending).await;
    assert_eq!(svc.updating(), None);
    assert_eq!(done.state, HelperJobState::Done, "{done:?}");
    assert_eq!(done.version.as_deref(), Some("2.56.1.2"));
    assert_eq!(done.scope, Scope::Everyone);
    assert_eq!(
        pc.installs(),
        [
            "upgrade --id Git.Git -e --source winget --scope machine --disable-interactivity \
          --accept-package-agreements --accept-source-agreements"
        ]
    );
}

#[tokio::test]
async fn no_to_windows_is_a_cancelled_update_and_can_be_tried_again() {
    // winget's own code for it, and Windows' 1223 as winget passes it on.
    for code in [0x8A15_010C, 0x8007_04C7] {
        let svc = HelperService::new(Pc::known(
            &[WINGET, GIT_FOR_ALL],
            Winget::Exits(code),
            GIT_PUBLISHED,
            Some("machine"),
        ));
        svc.check_updates().await;
        let done = svc.run(click(&svc, "git").await).await;
        assert_eq!(done.state, HelperJobState::Cancelled);
        assert_eq!(done.failure, Some(HelperFailure::DeclinedInInstaller));
        assert_eq!(done.version, None);
        let view = svc.view("git").await.unwrap();
        assert_eq!(view.installed.unwrap().version.as_deref(), Some("2.55.0"));
        assert!(view.offer.is_some(), "the button is back");
    }
}

/// Start an update of Git for everyone, stop it, and return how it ended.
async fn stopped_update(pc: Arc<Pc>) -> (HelperService, HelperJob) {
    let svc = HelperService::new(pc);
    svc.check_updates().await;
    let pending = click(&svc, "git").await;
    let id = pending.job().id;
    let running = tokio::spawn({
        let svc = svc.clone();
        async move { svc.run(pending).await }
    });
    svc.cancel(id).unwrap();
    while svc.job("git").unwrap().unwrap().state == HelperJobState::Running {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    // winget is gone, the installer perhaps not: the update is not over.
    let job = svc.job("git").unwrap().unwrap();
    assert_eq!(job.state, HelperJobState::Finishing);
    assert_eq!(svc.updating(), Some("Git"));
    assert_eq!(svc.view("claude-code").await.unwrap().offer, None);
    svc.stop_all(); // The emergency stop changes nothing here and does not wait.
    let done = running.await.unwrap();
    assert_eq!(svc.updating(), None);
    (svc, done)
}

fn hanging_update() -> Arc<Pc> {
    Pc::known(
        &[WINGET, GIT_FOR_ALL],
        Winget::Hangs,
        GIT_PUBLISHED,
        Some("machine"),
    )
}

#[tokio::test]
async fn after_stop_the_update_lasts_until_the_installer_is_gone() {
    let pc = hanging_update();
    pc.installer_looks.store(3, Ordering::SeqCst);
    let (_, done) = stopped_update(pc.clone()).await;
    assert_eq!(pc.installer_looks.load(Ordering::SeqCst), 0);
    // Stopped is stopped, but the version tells that it finished anyway.
    assert_eq!(done.state, HelperJobState::Cancelled);
    assert_eq!(done.failure, None);
    assert_eq!(done.version.as_deref(), Some("2.56.1.2"));
}

#[tokio::test]
async fn an_installer_that_cannot_be_seen_is_waited_for_a_fixed_time() {
    let start = std::time::Instant::now();
    let (svc, done) = stopped_update(hanging_update()).await;
    assert!(start.elapsed() >= Duration::from_millis(600));
    assert_eq!(
        (done.state, done.version),
        (HelperJobState::Cancelled, None)
    );
    assert_eq!(offer(&svc, "git").await.scope, Scope::Everyone);
}

#[tokio::test]
async fn as_administrator_nothing_is_updated_for_everyone() {
    let pc = hanging_update();
    pc.elevated.store(true, Ordering::SeqCst);
    let svc = HelperService::new(pc.clone());
    svc.check_updates().await;
    let view = svc.view("git").await.unwrap();
    assert_eq!(
        view.installed.unwrap().update_route,
        UpdateRoute::StartNormally
    );
    assert_eq!(view.offer, None);
    let consent = helper_app("git")
        .unwrap()
        .consent(HelperAction::Update, Scope::Everyone);
    let refused = svc
        .begin(&human_owner().await, "git", HelperAction::Update, &consent)
        .await;
    assert!(matches!(refused, Err(ProjectKitError::Conflict(_))));
    assert!(pc.installs().is_empty());
}

#[tokio::test]
async fn project_tools_are_updated_but_not_installed_from_here() {
    let svc = HelperService::new(Pc::new(&[WINGET], Winget::Nothing, PUBLISHED));
    assert_eq!(svc.view("node").await.unwrap().offer, None);

    let pc = Pc::known(
        &[
            WINGET,
            (
                "rustup",
                "D:/Rust/cargo/bin/rustup.exe",
                "rustup 1.29.2 (edbc831ce 2026-11-02)",
            ),
        ],
        Winget::Updates("rustup", "rustup 1.29.3 (edbc831ce 2026-11-02)"),
        "X\nVersion\n-------\n1.29.3\n",
        Some("user"),
    );
    let svc = HelperService::new(pc);
    svc.check_updates().await;
    assert_eq!(offer(&svc, "rust").await.scope, Scope::User);
    let done = svc.run(click(&svc, "rust").await).await;
    assert_eq!(done.state, HelperJobState::Done);
}

#[tokio::test]
async fn another_dotnet_is_not_the_dotnet_8_sdk() {
    let path = "C:/Program Files/dotnet/dotnet.exe";
    let look = async |says| {
        let pc = Pc::new(
            &[WINGET, ("dotnet", path, says)],
            Winget::Nothing,
            PUBLISHED,
        );
        let view = HelperService::new(pc).view("dotnet-sdk-8").await.unwrap();
        view.installed.and_then(|i| i.version)
    };
    assert_eq!(look("10.0.100 [C:/d/sdk]").await, None);
    let both = "8.0.428 [C:/d/sdk]\n10.0.100 [C:/d/sdk]";
    assert_eq!(look(both).await.as_deref(), Some("8.0.428"));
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
        (0x8A15_0102, HelperFailure::AnotherInstall),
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
    println!(
        "winget: {:?}, elevated: {}",
        Real.find("winget"),
        Real.elevated()
    );
    assert!(!Real.installer_running("Git.Git"), "nothing is installing");
    for view in HelperService::new(Arc::new(Real)).check_updates().await {
        println!("{}: {:?}\n  {:?}", view.id, view.installed, view.update);
        if view.installed.is_some() {
            assert!(!matches!(view.update, UpdateState::Unknown { .. }));
        }
    }
}
