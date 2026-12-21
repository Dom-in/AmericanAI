//! External agents through AppCore: the screen's list and status, owner-only
//! audited changes, the launch gate over the app's own pause, permission and
//! trust state, owner approval, and a real launch of the fake vendor CLI in
//! an employee's worktree. No vendor CLI needs to be installed.

use aai_app::AppCore;
use aai_app::ext_agents::{AccessKind, ExtRunInput, QUOTA_NOT_EXPOSED};
use aai_core::CoreError;
use aai_core::id::EmployeeId;
use aai_extagent::{
    Allowance, AuthConfig, AuthMode, ConnectionStatus, ExternalAgentSpec, LoginCommand,
    OutputFormat, PERM_CHANGE_FILES, PERM_EXTERNAL_AGENT, PromptDelivery, RunOutcome, RunStyle,
    Worktree,
};
use aai_org::{CompanyPatch, NewCompany, NewEmployee, RoleKind};
use aai_security::{Actor, AuditQuery};
use std::path::Path;
use std::process::Command;
use std::time::Duration;

const FAKE: &str = env!("CARGO_BIN_EXE_aai-app-fake-cli");

async fn world() -> (AppCore, Actor, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let core = AppCore::open_in_memory_at(&dir.path().join("ws"))
        .await
        .unwrap();
    let authority = core.security.take_session_authority().unwrap();
    authority.bootstrap_owner("Owner", None).await.unwrap();
    let (session, _) = authority.start_unlocked_session().await.unwrap();
    (core, session.actor(), dir)
}

fn fake_spec(id: &str) -> ExternalAgentSpec {
    ExternalAgentSpec {
        id: id.into(),
        display_name: format!("Fake {id}"),
        executable: FAKE.into(),
        args: vec!["writes".into(), "{prompt_file}".into()],
        prompt_delivery: PromptDelivery::FileArgument,
        output_format: OutputFormat::ClaudeStreamJson,
        env_passthrough: vec![],
        timeout_secs: 60,
        max_output_bytes: 1024 * 1024,
        version_args: vec!["--version".into()],
        default_model: None,
        auth: AuthConfig {
            mode: AuthMode::VendorLogin,
            vendor_login: Allowance::Allowed,
            api_key: Allowance::Allowed,
            terms_source: "test".into(),
            login: Some(LoginCommand {
                args: vec!["login".into()],
                instructions: "sign in".into(),
            }),
            status: None,
            key: None,
        },
        run_style: RunStyle::Headless,
        max_concurrent_runs: 1,
        concurrency_warning_acknowledged: false,
        concurrency_group: None,
        custom_cli_acknowledged: true,
        api_key_exposure_acknowledged: false,
        sandbox_notes: String::new(),
        account_of: None,
        account_dir: None,
    }
}

fn git(dir: &Path, args: &[&str]) {
    let st = Command::new("git")
        .args(args)
        .current_dir(dir)
        .status()
        .unwrap();
    assert!(st.success(), "git {args:?}");
}

fn worktree(root: &Path) -> Worktree {
    let dir = root.join("w1");
    std::fs::create_dir_all(&dir).unwrap();
    git(&dir, &["init", "-q"]);
    std::fs::write(dir.join("README.md"), "hello\n").unwrap();
    git(&dir, &["add", "README.md"]);
    git(
        &dir,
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
            "init",
        ],
    );
    git(&dir, &["branch", "base"]);
    Worktree::open(&dir, root).unwrap()
}

#[tokio::test]
async fn list_shows_presets_with_real_detection_and_honest_labels() {
    let (core, _owner, _dir) = world().await;
    let rows = core.ext_agents_list().await.unwrap();
    assert_eq!(rows.len(), aai_extagent::presets::all().len());
    for r in &rows {
        assert!(!r.saved);
        assert!(
            r.usage.is_none(),
            "no usage is shown before a CLI reports any"
        );
        assert_eq!(r.quota_note, QUOTA_NOT_EXPOSED);
        let expected = match r.spec.auth.mode {
            AuthMode::VendorLogin => AccessKind::Account,
            AuthMode::ApiKey => AccessKind::ApiKey,
        };
        assert_eq!(r.access, expected);
        // A preset the vendor does not allow is reported as such, not as signed in.
        if let Allowance::NotAllowed { .. } = r.spec.auth.allowance(r.spec.auth.mode) {
            assert!(matches!(
                r.connection,
                ConnectionStatus::NotAllowedByVendorTerms { .. }
            ));
        }
    }
    assert!(matches!(
        core.ext_agent_status("no-such-agent").await,
        Err(CoreError::NotFound { .. })
    ));
}

#[tokio::test]
async fn changes_need_a_person_and_are_audited() {
    let (core, owner, _dir) = world().await;
    let robot = Actor::Employee(EmployeeId::new());
    assert!(matches!(
        core.ext_agent_save(&robot, fake_spec("fake")).await,
        Err(CoreError::PermissionDenied(_))
    ));
    assert!(matches!(
        core.ext_agent_open_login(&Actor::System, "fake").await,
        Err(CoreError::PermissionDenied(_))
    ));
    // An unacknowledged custom CLI is refused before anything is stored.
    let mut raw = fake_spec("raw");
    raw.custom_cli_acknowledged = false;
    assert!(matches!(
        core.ext_agent_save(&owner, raw).await,
        Err(CoreError::Invalid(_))
    ));

    let saved = core
        .ext_agent_save(&owner, fake_spec("fake"))
        .await
        .unwrap();
    assert!(saved.enabled);
    let view = core.ext_agent_status("fake").await.unwrap();
    assert!(view.saved);
    assert!(view.detection.installed, "{:?}", view.detection);
    assert_eq!(
        view.detection.version.as_deref(),
        Some("fake-cli 1.2.3 (test)")
    );
    assert!(matches!(view.connection, ConnectionStatus::Unknown { .. }));
    assert!(!view.warnings.is_empty(), "custom CLI warning shown");

    let off = core
        .ext_agent_set_enabled(&owner, "fake", false)
        .await
        .unwrap();
    assert!(!off.enabled);
    assert!(core.ext_agent_remove(&owner, "fake").await.unwrap());
    assert!(!core.ext_agent_remove(&owner, "fake").await.unwrap());

    let audit = core
        .security
        .query_audit(&owner, &AuditQuery::default())
        .await
        .unwrap()
        .entries;
    let changes: Vec<_> = audit
        .iter()
        .filter_map(|e| e.details.get("external_agent").and(e.details.get("change")))
        .filter_map(|c| c.as_str())
        .collect();
    for c in ["save", "set_enabled", "remove"] {
        assert!(changes.contains(&c), "{c} audited: {changes:?}");
    }
}

#[tokio::test]
async fn a_run_goes_through_the_gate_the_owner_and_the_fake_cli() {
    let (core, owner, dir) = world().await;
    let company = core
        .org
        .create_company(NewCompany::named("Studio"))
        .await
        .unwrap();
    let mut policy = company.policy.clone();
    policy.allowed_tools.push(PERM_EXTERNAL_AGENT.into());
    core.org
        .update_company(
            company.id,
            CompanyPatch {
                policy: Some(policy),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let mut hire = NewEmployee::new(company.id, "Ada", "Developer", RoleKind::Specialist);
    hire.profile.tool_permissions = vec![PERM_EXTERNAL_AGENT.into(), PERM_CHANGE_FILES.into()];
    let ada = core.org.hire_employee(hire).await.unwrap().id;
    let bob = core
        .org
        .hire_employee(NewEmployee::new(
            company.id,
            "Bob",
            "Developer",
            RoleKind::Specialist,
        ))
        .await
        .unwrap()
        .id;
    core.ext_agent_save(&owner, fake_spec("fake"))
        .await
        .unwrap();
    let root = dir.path().join("worktrees");
    std::fs::create_dir_all(&root).unwrap();
    let wt_path = worktree(&root).path().to_path_buf();
    let input = |employee, launch: &str| ExtRunInput {
        company: company.id,
        employee,
        launch_ref: launch.into(),
        repository: "repo-1".into(),
        own_folder: None,
        spec_id: "fake".into(),
        worktree: Worktree::open(&wt_path, &root).unwrap(),
        prompt: "add hello".into(),
        base_ref: Some("base".into()),
        permissions: None,
    };
    let denied = |o: RunOutcome, why: &str| match o {
        RunOutcome::Denied { reason } => assert!(reason.contains(why), "{reason}"),
        other => panic!("expected a denial ({why}), got {other:?}"),
    };

    // Permission from the employee's own profile.
    denied(
        core.ext_agent_run(input(bob, "t1")).await.unwrap(),
        PERM_EXTERNAL_AGENT,
    );
    // The CLI loads repository config: refused until the owner trusts the repository.
    denied(
        core.ext_agent_run(input(ada, "t1")).await.unwrap(),
        "trusted",
    );
    assert!(matches!(
        core.ext_agent_set_repo_trusted(&Actor::System, company.id, "repo-1", true)
            .await,
        Err(CoreError::PermissionDenied(_))
    ));
    core.ext_agent_set_repo_trusted(&owner, company.id, "repo-1", true)
        .await
        .unwrap();
    // The team's "stop the company's work" is seen by the gate.
    core.company_work_stop(&owner, company.id).await.unwrap();
    denied(
        core.ext_agent_run(input(ada, "t1")).await.unwrap(),
        "paused",
    );
    core.company_work_start(&owner, company.id).await.unwrap();

    // First use waits for the owner.
    let request = match core.ext_agent_run(input(ada, "t1")).await.unwrap() {
        RunOutcome::NeedsApproval { request } => request,
        other => panic!("expected an approval request, got {other:?}"),
    };
    let pending = core.ext_agent_approvals().await.unwrap();
    assert_eq!(pending.len(), 1);
    assert!(matches!(
        core.ext_agent_decide(&Actor::Employee(ada), &request.id, true)
            .await,
        Err(CoreError::PermissionDenied(_))
    ));
    // Under the emergency stop approving is refused; it stays waiting.
    core.set_emergency_stop(true).await.unwrap();
    assert!(matches!(
        core.ext_agent_decide(&owner, &request.id, true).await,
        Err(e) if e.is_refused_for(aai_core::RefusalCode::EmergencyStop)
    ));
    core.set_emergency_stop(false).await.unwrap();
    assert_eq!(core.ext_agent_approvals().await.unwrap().len(), 1);
    core.ext_agent_decide(&owner, &request.id, true)
        .await
        .unwrap();
    assert!(core.ext_agent_approvals().await.unwrap().is_empty());

    let report = match core.ext_agent_run(input(ada, "t1")).await.unwrap() {
        RunOutcome::Finished(report) => report,
        other => panic!("expected a finished run, got {other:?}"),
    };
    assert_eq!(report.exit_code, Some(0));
    assert!(
        report
            .change_set
            .files
            .iter()
            .any(|f| f.path == "hello.txt"),
        "{:?}",
        report.change_set
    );
    assert!(report.fenced_summary.contains("Done: add hello"));

    // The emergency stop refuses new runs.
    core.set_emergency_stop(true).await.unwrap();
    denied(
        core.ext_agent_run(input(ada, "t2")).await.unwrap(),
        "emergency stop",
    );
    core.set_emergency_stop(false).await.unwrap();

    // Taking the permission back stops what runs on it, and only that.
    let beat = dir.path().join("beat");
    let mut slow = fake_spec("slow");
    slow.args = vec![
        "spawn-child".into(),
        beat.display().to_string(),
        "{prompt_file}".into(),
    ];
    core.ext_agent_save(&owner, slow).await.unwrap();
    let slow = |launch: &str| ExtRunInput {
        spec_id: "slow".into(),
        ..input(ada, launch)
    };
    if let RunOutcome::NeedsApproval { request } = core.ext_agent_run(slow("t3")).await.unwrap() {
        core.ext_agent_decide(&owner, &request.id, true)
            .await
            .unwrap();
    }
    let run = tokio::spawn({
        let (core, input) = (core.clone(), slow("t3"));
        async move { core.ext_agent_run(input).await }
    });
    while !beat.exists() {
        assert!(!run.is_finished(), "it ended before it started");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let take_back = async |who| {
        core.extension_grant_set(&owner, company.id, Some(who), PERM_EXTERNAL_AGENT, false)
            .await
            .unwrap();
    };
    take_back(bob).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(
        !run.is_finished(),
        "a colleague's permission is not this one"
    );
    take_back(ada).await;
    let ended = tokio::time::timeout(Duration::from_secs(30), run)
        .await
        .expect("the run stops")
        .unwrap();
    match ended {
        Err(e) => assert!(e.to_string().contains("the process tree was killed"), "{e}"),
        other => panic!("expected a stopped run, got {other:?}"),
    }
    denied(
        core.ext_agent_run(slow("t3")).await.unwrap(),
        PERM_EXTERNAL_AGENT,
    );
}

type Running = tokio::task::JoinHandle<aai_core::CoreResult<RunOutcome>>;

#[tokio::test]
async fn every_way_of_removing_the_permission_stops_running_work() {
    let (core, owner, dir) = world().await;
    let company = core
        .org
        .create_company(NewCompany::named("Studio"))
        .await
        .unwrap();
    let allowing = |allow: bool| {
        let mut policy = company.policy.clone();
        policy.allowed_tools.retain(|t| t != PERM_EXTERNAL_AGENT);
        if allow {
            policy.allowed_tools.push(PERM_EXTERNAL_AGENT.into());
        }
        CompanyPatch {
            policy: Some(policy),
            ..Default::default()
        }
    };
    core.admin_update_company(&owner, company.id, allowing(true))
        .await
        .unwrap();
    let hire = |name: &str| {
        let mut e = NewEmployee::new(company.id, name, "Developer", RoleKind::Specialist);
        e.profile.tool_permissions = vec![PERM_EXTERNAL_AGENT.into(), PERM_CHANGE_FILES.into()];
        e
    };
    let ada = core.org.hire_employee(hire("Ada")).await.unwrap().id;
    let cy = core.org.hire_employee(hire("Cy")).await.unwrap().id;
    core.ext_agent_set_repo_trusted(&owner, company.id, "repo-1", true)
        .await
        .unwrap();
    let root = dir.path().join("worktrees");
    std::fs::create_dir_all(&root).unwrap();
    let wt_path = worktree(&root).path().to_path_buf();
    let input = |employee, launch: &str| ExtRunInput {
        company: company.id,
        employee,
        launch_ref: launch.into(),
        repository: "repo-1".into(),
        own_folder: None,
        spec_id: format!("slow-{launch}"),
        worktree: Worktree::open(&wt_path, &root).unwrap(),
        prompt: "add hello".into(),
        base_ref: Some("base".into()),
        permissions: None,
    };
    // Starts a run and waits until the fake app is working. Each run has its
    // own app entry and heartbeat file, so an earlier run cannot answer for it.
    #[allow(clippy::async_yields_async)]
    let start = async |employee, launch: &str| {
        let beat = dir.path().join(format!("beat-{launch}"));
        let mut slow = fake_spec(&format!("slow-{launch}"));
        slow.args = vec![
            "spawn-child".into(),
            beat.display().to_string(),
            "{prompt_file}".into(),
        ];
        core.ext_agent_save(&owner, slow).await.unwrap();
        if let RunOutcome::NeedsApproval { request } =
            core.ext_agent_run(input(employee, launch)).await.unwrap()
        {
            core.ext_agent_decide(&owner, &request.id, true)
                .await
                .unwrap();
        }
        let run = tokio::spawn({
            let (core, input) = (core.clone(), input(employee, launch));
            async move { core.ext_agent_run(input).await }
        });
        while !beat.exists() {
            assert!(!run.is_finished(), "{launch} ended before it started");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        run
    };
    let stopped = async |run: Running, why: &str| {
        let ended = tokio::time::timeout(Duration::from_secs(30), run)
            .await
            .unwrap_or_else(|_| panic!("{why}: the run goes on"))
            .unwrap();
        match ended {
            Err(e) => assert!(
                e.to_string().contains("the process tree was killed"),
                "{why}: {e}"
            ),
            other => panic!("{why}: expected a stopped run, got {other:?}"),
        }
    };
    let goes_on = async |run: &Running, why: &str| {
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert!(!run.is_finished(), "{why}");
    };

    // The company stops allowing the agent apps in its own settings.
    let run = start(ada, "c1").await;
    let mut other = company.policy.clone();
    other.allowed_tools.push(PERM_EXTERNAL_AGENT.into());
    other.recruitment_requires_approval = !other.recruitment_requires_approval;
    core.admin_update_company(
        &owner,
        company.id,
        CompanyPatch {
            policy: Some(other),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    goes_on(&run, "a policy change that keeps the permission").await;
    core.admin_update_company(&owner, company.id, allowing(false))
        .await
        .unwrap();
    stopped(run, "the company's settings").await;
    core.admin_update_company(&owner, company.id, allowing(true))
        .await
        .unwrap();

    // The employee is suspended; editing their name is not.
    let run = start(ada, "c2").await;
    core.admin_update_employee(
        &owner,
        ada,
        aai_org::EmployeePatch {
            name: Some("Ada L".into()),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    goes_on(&run, "a new name keeps the permission").await;
    core.admin_set_employee_status(&owner, ada, aai_org::EmploymentStatus::Suspended)
        .await
        .unwrap();
    stopped(run, "suspension").await;

    // The employee is retired.
    let run = start(cy, "c3").await;
    core.admin_retire_employee(&owner, cy).await.unwrap();
    stopped(run, "retirement").await;
}
