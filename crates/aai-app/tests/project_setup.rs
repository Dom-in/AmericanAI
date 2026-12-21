//! Project setup and the missing-tool popup through AppCore: detection of a
//! real checkout, the owner's plan edit with revisions, build settings, the
//! rules preview, and the install flow from Download (a person, audited) to
//! the one-use pre-approval and the verified result. Probes are scripted;
//! nothing is installed.

use aai_app::AppCore;
use aai_app::project_setup::Assignee;
use aai_core::CoreError;
use aai_git::service::NewConnectedRepo;
use aai_git::{PrMode, RepoPolicy, Templates};
use aai_org::{NewCompany, NewEmployee, RoleKind};
use aai_projectkit::install::{InstallState, PreapprovalUse, recipe_for};
use aai_projectkit::prereq::ProbeOutcome;
use aai_projectkit::{PROJECT_RULES_BEGIN, Prober};
use aai_security::{
    Actor, AuditOutcome, AuditQuery, CompanyScope, NewCredential, NewUser, Role, Secret,
};
use async_trait::async_trait;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// Git is installed; Rust only once `installed` is set.
#[derive(Default)]
struct Probes {
    installed: AtomicBool,
}

#[async_trait]
impl Prober for Probes {
    async fn probe(&self, program: &'static str, args: &'static [&'static str]) -> ProbeOutcome {
        let ran = |text: &str| ProbeOutcome::Ran {
            ok: true,
            text: text.into(),
        };
        match (program, args.first().copied()) {
            ("git", _) => ran("git version 2.47.0.windows.1"),
            ("rustc" | "cargo", _) if self.installed.load(Ordering::SeqCst) => {
                ran("rustc 1.100.1 (aaaaaaaaa 2026-11-01)")
            }
            _ => ProbeOutcome::NotFound,
        }
    }
}

fn run_git(dir: &Path, args: &[&str]) {
    let st = std::process::Command::new("git")
        .args(args)
        .current_dir(dir)
        .status()
        .unwrap();
    assert!(st.success(), "git {args:?}");
}

fn checkout(dir: &Path) {
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(
        dir.join("Cargo.toml"),
        "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )
    .unwrap();
    std::fs::write(dir.join("src/main.rs"), "fn main() {}\n").unwrap();
    std::fs::write(
        dir.join("CONTRIBUTING.md"),
        "# Contributing\n\n**Open pull requests against `dev`.**\n\n## Build and test\n\n```powershell\ncargo test --locked\n```\n",
    )
    .unwrap();
    run_git(dir, &["init", "-q"]);
    run_git(dir, &["add", "."]);
    run_git(
        dir,
        &[
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@example.com",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-q",
            "-m",
            "feat: start",
        ],
    );
}

#[tokio::test]
async fn project_setup_and_the_install_flow_end_to_end() {
    let dir = tempfile::tempdir().unwrap();
    let core = AppCore::open_in_memory_at(&dir.path().join("ws"))
        .await
        .unwrap();
    let probes = Arc::new(Probes::default());
    core.project_setup
        .prober
        .set(probes.clone() as Arc<dyn Prober>);
    let authority = core.security.take_session_authority().unwrap();
    // With a passphrase, so the owner can add the outsider below.
    let owner_pass = "Owner-long-Passw0rd";
    let boot = authority
        .bootstrap_owner("Owner", Some(NewCredential::password(owner_pass)))
        .await
        .unwrap();
    let owner = authority
        .login(boot.owner.id, &Secret::new(owner_pass.to_string()))
        .await
        .unwrap()
        .0
        .actor();

    let company = core
        .org
        .create_company(installing_company())
        .await
        .unwrap()
        .id;
    let mut boss = NewEmployee::new(company, "Ceo Cat", "CEO", RoleKind::Ceo);
    boss.profile.tool_permissions = vec!["shell.run".into(), "shell.unrestricted".into()];
    let boss = core.org.hire_employee(boss).await.unwrap().id;

    let clone = dir.path().join("clone");
    checkout(&clone);
    let repo = core
        .git
        .connect_repository(NewConnectedRepo {
            account_id: None,
            company_id: None,
            project_id: None,
            owner: "acme".into(),
            name: "demo".into(),
            default_branch: Some("main".into()),
            local_path: Some(clone.clone()),
            pr_mode: PrMode::AutoPr,
            merge_strategy: aai_git::provider::MergeStrategy::Squash,
            policy: RepoPolicy::default(),
            templates: Templates::default(),
        })
        .await
        .unwrap()
        .id;

    // Before detection: an honest empty panel, nothing missing yet.
    let empty = core.project_setup_get(repo).await.unwrap();
    assert!(empty.profile.is_none() && empty.prereqs.is_none());
    assert!(core.prereqs_list_missing().await.unwrap().is_empty());

    // Detection of the real checkout.
    let view = core.project_setup_detect(repo).await.unwrap();
    let plan = view.plan.expect("a plan after detection");
    assert!(view.detected_at.is_some());
    assert!(
        plan.effective
            .steps
            .iter()
            .any(|s| s.command.contains("cargo")),
        "{:?}",
        plan.effective.steps
    );
    let rules = core.project_preview_rules(repo).await.unwrap();
    assert!(rules.block.contains(PROJECT_RULES_BEGIN));

    // The owner edits the plan; a stale revision is a conflict.
    assert!(matches!(
        core.project_plan_save(&Actor::System, repo, plan.effective.clone(), plan.revision)
            .await,
        Err(CoreError::PermissionDenied(_))
    ));
    let saved = core
        .project_plan_save(&owner, repo, plan.effective.clone(), plan.revision)
        .await
        .unwrap();
    assert!(saved.owner_edited);
    assert!(matches!(
        core.project_plan_save(&owner, repo, plan.effective.clone(), plan.revision)
            .await,
        Err(CoreError::Conflict(_))
    ));
    assert!(
        !core
            .project_plan_reset(&owner, repo)
            .await
            .unwrap()
            .owner_edited
    );

    // Build settings are validated and read back.
    let mut build = view.build.clone();
    build.target_dir = Some("relative/target".into());
    assert!(
        core.project_build_settings_set(&owner, repo, build.clone())
            .await
            .is_err()
    );
    build.target_dir = Some(dir.path().join("target"));
    build.max_parallel_builds = 2;
    let back = core
        .project_build_settings_set(&owner, repo, build)
        .await
        .unwrap();
    assert_eq!(back.max_parallel_builds, 2);

    // Rust is missing and has a recipe: the popup lists it.
    let report = core.project_prereqs_check(repo).await.unwrap();
    assert!(report.items.iter().any(|i| i.id == "rust" && !i.ok));
    let missing = core.prereqs_list_missing().await.unwrap();
    let rust = missing
        .iter()
        .find(|m| m.prereq.id == "rust")
        .expect("rust missing");
    assert_eq!(
        rust.command_with_licence,
        Some(recipe_for("rust").unwrap().command(true))
    );
    let options = core.prereqs_list_assignees(&owner, "rust").await.unwrap();
    assert!(
        options
            .iter()
            .any(|o| o.employee_id == boss && o.is_boss && o.can_install)
    );

    // Someone outside the company neither sees the missing tool nor who
    // could install it, and cannot hide it; each refusal is audited.
    let outsider = {
        let pass = "Outsider-long-Passw0rd";
        let new = NewUser {
            display_name: "Outsider".into(),
            role: Role::Member,
            scope: CompanyScope::only([]),
            credential: NewCredential::password(pass),
        };
        let user = core.security.create_user(&owner, new).await.unwrap();
        authority
            .login(user.id, &Secret::new(pass.to_string()))
            .await
            .unwrap()
            .0
            .actor()
    };
    assert!(
        core.prereqs_list_missing_for(&outsider)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(
        core.prereqs_list_missing_for(&owner)
            .await
            .unwrap()
            .iter()
            .any(|m| m.prereq.id == "rust")
    );
    assert!(matches!(
        core.prereqs_list_assignees(&outsider, "rust").await,
        Err(CoreError::PermissionDenied(_))
    ));
    let later = chrono::Utc::now() + chrono::Duration::days(1);
    assert!(matches!(
        core.prereqs_dismiss(&outsider, "rust", later).await,
        Err(CoreError::PermissionDenied(_))
    ));
    let denied = AuditQuery {
        outcome: Some(AuditOutcome::Denied),
        ..Default::default()
    };
    let denied = core.security.audit().query(&denied).await.unwrap().entries;
    assert!(denied.iter().any(|e| e.action == "employee.view"));
    assert!(denied.iter().any(|e| e.action == "company.update"));

    // Only a signed-in person can ask; the request is audited as a package install.
    assert!(matches!(
        core.prereqs_request_install(&Actor::Employee(boss), "rust", Assignee::Boss, false)
            .await,
        Err(CoreError::PermissionDenied(_))
    ));
    let request = core
        .prereqs_request_install(&owner, "rust", Assignee::Boss, false)
        .await
        .unwrap();
    let id = request.request_id.to_string();
    let status = core.prereqs_install_status(&id).await.unwrap();
    assert_eq!(status.state, InstallState::Waiting);
    let audit = core
        .security
        .query_audit(&owner, &AuditQuery::default())
        .await
        .unwrap()
        .entries;
    assert!(
        audit
            .iter()
            .any(|e| e.details.get("prereq_id").and_then(|v| v.as_str()) == Some("rust")),
        "the Download click is on the audit trail"
    );

    // The pre-approval covers exactly that command, once, for that employee.
    let args = recipe_for("rust").unwrap().shell_run_args(false);
    let other = core.org.hire_employee(NewEmployee::new(
        company,
        "Dev",
        "Dev",
        RoleKind::Specialist,
    ));
    let other = other.await.unwrap().id;
    assert_eq!(
        core.install_preapproval(other, &args).await.unwrap(),
        PreapprovalUse::None
    );
    let rec = match core.install_preapproval(boss, &args).await.unwrap() {
        PreapprovalUse::Approved(rec) => rec,
        other => panic!("expected the pre-approval, got {other:?}"),
    };
    assert_eq!(
        core.install_preapproval(boss, &args).await.unwrap(),
        PreapprovalUse::None
    );

    // winget "finished"; the verify probe now finds rustc.
    probes.installed.store(true, Ordering::SeqCst);
    let done = core
        .install_complete(rec.id, Some(0), "Successfully installed")
        .await
        .unwrap();
    assert_eq!(done.state, InstallState::Installed);
    assert_eq!(done.version.as_deref(), Some("1.100.1"));
    assert!(
        core.prereqs_list_missing()
            .await
            .unwrap()
            .iter()
            .all(|m| m.prereq.id != "rust")
    );

    // "Remind me later" is limited to 30 days; the download page is fixed by id.
    let now = chrono::Utc::now();
    assert!(
        core.prereqs_dismiss(&owner, "rust", now + chrono::Duration::days(31))
            .await
            .is_err()
    );
    core.prereqs_dismiss(&owner, "rust", now + chrono::Duration::days(1))
        .await
        .unwrap();
    assert!(
        core.prereqs_download_page("rust")
            .unwrap()
            .starts_with("https://")
    );
    assert!(core.prereqs_download_page("https://evil.example").is_err());
}

/// winget is not on the command allowlist: the owner must let the company
/// grant `shell.unrestricted` before anyone can run an install.
fn installing_company() -> NewCompany {
    let mut c = NewCompany::named("Studio");
    c.policy.allowed_tools.push("shell.unrestricted".into());
    c
}
