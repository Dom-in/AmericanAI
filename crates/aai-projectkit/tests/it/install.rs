use crate::prereq::Scripted;
use aai_core::id::{CompanyId, EmployeeId, TaskId};
use aai_projectkit::install::{
    Assignee, AssigneeCandidate, AssigneeDirectory, DismissalBook, InstallNotifier, InstallRecord,
    InstallService, InstallState, InstallTaskSink, PreapprovalUse, RECIPES, missing_prereqs,
    recipe_for,
};
use aai_projectkit::prereq::{PrereqReport, PrereqStatus, ProbeOutcome};
use aai_projectkit::{KitResult, ProjectKitError};
use aai_storage::Db;
use async_trait::async_trait;
use chrono::Duration;
use std::sync::{Arc, Mutex};

struct Org {
    boss: EmployeeId,
    dev: EmployeeId,
    intern: EmployeeId,
}

#[async_trait]
impl AssigneeDirectory for Org {
    async fn candidates(&self, _company: CompanyId) -> KitResult<Vec<AssigneeCandidate>> {
        let c = |id, name: &str, boss, can| AssigneeCandidate {
            employee_id: id,
            name: name.into(),
            role_label: if boss {
                "CEO".into()
            } else {
                "Engineer".into()
            },
            is_boss: boss,
            active: true,
            can_run_commands: can,
        };
        Ok(vec![
            c(self.dev, "Ada", false, true),
            c(self.boss, "Grace", true, true),
            c(self.intern, "Bob", false, false),
        ])
    }
}

#[derive(Default)]
struct Tasks {
    made: Mutex<Vec<(EmployeeId, String, String)>>,
    fail: bool,
}

#[async_trait]
impl InstallTaskSink for Tasks {
    async fn create_install_task(
        &self,
        _c: CompanyId,
        e: EmployeeId,
        title: &str,
        body: &str,
    ) -> KitResult<TaskId> {
        if self.fail {
            return Err(ProjectKitError::Invalid("task service down".into()));
        }
        self.made
            .lock()
            .unwrap()
            .push((e, title.into(), body.into()));
        Ok(TaskId::new())
    }
}

#[derive(Default)]
struct Notes(Mutex<Vec<InstallState>>);

#[async_trait]
impl InstallNotifier for Notes {
    async fn install_finished(&self, r: &InstallRecord) -> KitResult<()> {
        self.0.lock().unwrap().push(r.state);
        Ok(())
    }
}

struct Setup {
    svc: InstallService,
    org: Arc<Org>,
    tasks: Arc<Tasks>,
    notes: Arc<Notes>,
    company: CompanyId,
}

async fn setup(fail_tasks: bool) -> Setup {
    let db = Db::open_in_memory().await.unwrap();
    let org = Arc::new(Org {
        boss: EmployeeId::new(),
        dev: EmployeeId::new(),
        intern: EmployeeId::new(),
    });
    let tasks = Arc::new(Tasks {
        fail: fail_tasks,
        ..Tasks::default()
    });
    let notes = Arc::new(Notes::default());
    let svc = InstallService::new(&db, org.clone(), tasks.clone(), notes.clone());
    Setup {
        svc,
        org,
        tasks,
        notes,
        company: CompanyId::new(),
    }
}

/// A real human actor: the owner of a fresh installation, with its own
/// in-memory security database (the in-memory test DB has one connection).
pub(crate) async fn human_owner() -> aai_security::Actor {
    let db = Db::open_in_memory().await.unwrap();
    let svc = aai_security::SecurityService::new(
        db,
        aai_core::EventBus::new(16),
        Arc::new(aai_security::MemoryKeyProvider::new()),
    );
    let authority = svc.take_session_authority().unwrap();
    authority.bootstrap_owner("Owner", None).await.unwrap();
    let (session, _token) = authority.start_unlocked_session().await.unwrap();
    session.actor()
}

#[test]
fn recipes_are_fixed_winget_commands() {
    for r in RECIPES {
        assert_eq!(
            r.command(false),
            format!("winget install --id {} -e --source winget", r.package)
        );
        assert!(
            r.command(true)
                .ends_with("--accept-package-agreements --accept-source-agreements")
        );
        assert!(
            r.source_url
                .starts_with("https://github.com/microsoft/winget-pkgs/tree/master/manifests/")
        );
        assert!(r.fallback_url.starts_with("https://"));
        assert!(
            aai_projectkit::prereq::PROBES.contains(&r.verify),
            "{}",
            r.id
        );
    }
    assert_eq!(recipe_for("rust").unwrap().package, "Rustlang.Rustup");
    assert_eq!(
        recipe_for("dotnet-sdk-8").unwrap().package,
        "Microsoft.DotNet.SDK.8"
    );
    assert!(recipe_for("rust-clippy").is_none());
}

#[test]
fn missing_list_has_recipes_and_dismissals() {
    let st = |id: &str, ok| PrereqStatus {
        id: id.into(),
        name: id.into(),
        needed_by: "x's checks use y".into(),
        required: None,
        found: None,
        ok,
        message: String::new(),
    };
    let report = PrereqReport {
        items: vec![
            st("rust", false),
            st("rust-clippy", false),
            st("git", true),
            st("node", false),
        ],
        winget_available: true,
    };
    let book = DismissalBook::new();
    let now = aai_core::now();
    book.dismiss("node", now + Duration::hours(24), now)
        .unwrap();
    assert!(book.dismiss("node", now + Duration::days(31), now).is_err());
    let m = missing_prereqs(&report, &book, now).unwrap();
    assert_eq!(
        m.iter().map(|x| x.id.as_str()).collect::<Vec<_>>(),
        vec!["rust", "node"]
    );
    assert_eq!(m[0].package, "Rustlang.Rustup");
    assert!(m[0].winget_available);
    assert!(m[0].dismissed_until.is_none());
    assert!(m[1].dismissed_until.is_some());
    let later = missing_prereqs(&report, &book, now + Duration::hours(25)).unwrap();
    assert!(later[1].dismissed_until.is_none());
}

#[tokio::test]
async fn download_defaults_to_the_boss_and_preapproves_one_exact_use() {
    let owner = human_owner().await;
    let s = setup(false).await;
    let opts = s.svc.list_assignees(s.company).await.unwrap();
    assert!(opts[0].is_boss);
    let bob = opts.iter().find(|o| o.name == "Bob").unwrap();
    assert!(!bob.can_install && bob.reason.as_deref().unwrap().contains("running commands"));

    let now = aai_core::now();
    let req = s
        .svc
        .request_install("rust", s.company, Assignee::Boss, false, &owner, now)
        .await
        .unwrap();
    let made = s.tasks.made.lock().unwrap().clone();
    assert_eq!(made.len(), 1);
    assert_eq!(made[0].0, s.org.boss);
    assert_eq!(made[0].1, "Install Rust using recipe winget-rustup");
    assert!(
        made[0]
            .2
            .contains("winget install --id Rustlang.Rustup -e --source winget")
    );
    assert_eq!(
        s.svc.status(req.request_id).await.unwrap().state,
        InstallState::Waiting
    );

    // A second click while it is open is refused.
    let dup = s
        .svc
        .request_install("rust", s.company, Assignee::Boss, false, &owner, now)
        .await
        .unwrap_err();
    assert!(dup.to_string().contains("already requested"));

    let exact = recipe_for("rust").unwrap().shell_run_args(false);
    let other = serde_json::json!({"program": "winget", "args": ["install", "--id", "Evil.Package", "-e", "--source", "winget"]});
    assert_eq!(
        s.svc
            .use_preapproval(s.org.boss, &other, now)
            .await
            .unwrap(),
        PreapprovalUse::None
    );
    assert_eq!(
        s.svc.use_preapproval(s.org.dev, &exact, now).await.unwrap(),
        PreapprovalUse::None,
        "another employee"
    );
    let script =
        serde_json::json!({"command": "winget install --id Rustlang.Rustup -e --source winget"});
    assert_eq!(
        s.svc
            .use_preapproval(s.org.boss, &script, now)
            .await
            .unwrap(),
        PreapprovalUse::None,
        "shell form is not pre-approved"
    );
    match s
        .svc
        .use_preapproval(s.org.boss, &exact, now)
        .await
        .unwrap()
    {
        PreapprovalUse::Approved(r) => assert_eq!(r.state, InstallState::Installing),
        other => panic!("{other:?}"),
    }
    assert_eq!(
        s.svc
            .use_preapproval(s.org.boss, &exact, now)
            .await
            .unwrap(),
        PreapprovalUse::None,
        "one use only"
    );

    let prober = Scripted::with(&[("rustc --version", "rustc 1.92.0 (x 2026-01-01)")]);
    let done = s
        .svc
        .complete(
            req.request_id,
            Some(0),
            "Successfully installed",
            &prober,
            now,
        )
        .await
        .unwrap();
    assert_eq!(done.state, InstallState::Installed);
    assert_eq!(done.version.as_deref(), Some("1.92.0"));
    assert_eq!(*s.notes.0.lock().unwrap(), vec![InstallState::Installed]);
    assert!(
        s.svc
            .complete(req.request_id, Some(0), "", &prober, now)
            .await
            .is_err(),
        "final once"
    );
    // A finished request frees the tool for a new request.
    s.svc
        .request_install("rust", s.company, Assignee::Boss, true, &owner, now)
        .await
        .unwrap();
}

#[tokio::test]
async fn preapproval_expires_and_licence_tick_changes_the_bound_command() {
    let owner = human_owner().await;
    let s = setup(false).await;
    let now = aai_core::now();
    s.svc
        .request_install(
            "node",
            s.company,
            Assignee::Employee {
                employee_id: s.org.dev,
            },
            true,
            &owner,
            now,
        )
        .await
        .unwrap();
    let without = recipe_for("node").unwrap().shell_run_args(false);
    assert_eq!(
        s.svc
            .use_preapproval(s.org.dev, &without, now)
            .await
            .unwrap(),
        PreapprovalUse::None
    );
    let with = recipe_for("node").unwrap().shell_run_args(true);
    let late = now + Duration::minutes(31);
    assert!(
        matches!(s.svc.use_preapproval(s.org.dev, &with, late).await.unwrap(), PreapprovalUse::Expired(m) if m.contains("expired"))
    );
}

#[tokio::test]
async fn refusals_and_failures_are_recorded_not_swallowed() {
    let owner = human_owner().await;
    let s = setup(false).await;
    let now = aai_core::now();
    let bob = Assignee::Employee {
        employee_id: s.org.intern,
    };
    assert!(
        s.svc
            .request_install("git", s.company, bob, false, &owner, now)
            .await
            .unwrap_err()
            .to_string()
            .contains("Bob cannot install")
    );
    for robot in [
        aai_security::Actor::System,
        aai_security::Actor::Employee(s.org.boss),
    ] {
        let err = s
            .svc
            .request_install("git", s.company, Assignee::Boss, false, &robot, now)
            .await
            .unwrap_err();
        assert!(matches!(err, ProjectKitError::NotAuthorised(_)), "{err}");
    }
    assert!(
        s.svc
            .request_install("rust-clippy", s.company, Assignee::Boss, false, &owner, now)
            .await
            .is_err()
    );

    let req = s
        .svc
        .request_install("git", s.company, Assignee::Boss, false, &owner, now)
        .await
        .unwrap();
    let missing = Scripted::default();
    let done = s
        .svc
        .complete(req.request_id, Some(0), "ok", &missing, now)
        .await
        .unwrap();
    assert_eq!(done.state, InstallState::Failed);
    assert!(done.error.unwrap().contains("restart AmericanAI"));

    let req = s
        .svc
        .request_install("pwsh", s.company, Assignee::Boss, false, &owner, now)
        .await
        .unwrap();
    let done = s
        .svc
        .complete(req.request_id, Some(1603), "MSI error", &missing, now)
        .await
        .unwrap();
    assert_eq!(done.error.as_deref(), Some("winget exited with 1603"));
    assert!(done.details.unwrap().contains("MSI error"));

    let req = s
        .svc
        .request_install("node", s.company, Assignee::Boss, false, &owner, now)
        .await
        .unwrap();
    let cancelled = s.svc.cancel(req.request_id, &owner, now).await.unwrap();
    assert_eq!(cancelled.state, InstallState::Failed);
    assert_eq!(s.notes.0.lock().unwrap().len(), 3);

    let broken = setup(true).await;
    let err = broken
        .svc
        .request_install("git", broken.company, Assignee::Boss, false, &owner, now)
        .await
        .unwrap_err();
    assert!(err.to_string().contains("task service down"));
    assert_eq!(*broken.notes.0.lock().unwrap(), vec![InstallState::Failed]);
    let _ = ProbeOutcome::NotFound;
}
