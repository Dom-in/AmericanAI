//! The spending limits in front of an external agent CLI: a capped company
//! refuses the run before the process starts and before the owner is asked;
//! the screen gets a plain reason.

use aai_app::AppCore;
use aai_app::ext_agents::ExtRunInput;
use aai_budget::{Limit, Money, Period, Scope};
use aai_core::id::{CompanyId, EmployeeId};
use aai_extagent::{
    Allowance, AuthConfig, AuthMode, ExternalAgentSpec, LoginCommand, OutputFormat,
    PERM_CHANGE_FILES, PERM_EXTERNAL_AGENT, PromptDelivery, RunOutcome, RunStyle, Worktree,
};
use aai_org::{CompanyPatch, NewCompany, NewEmployee, RoleKind};
use aai_security::Actor;
use std::path::{Path, PathBuf};
use std::process::Command;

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

struct Setup {
    core: AppCore,
    owner: Actor,
    company: CompanyId,
    ada: EmployeeId,
    root: PathBuf,
    wt: PathBuf,
    _dir: tempfile::TempDir,
}

async fn setup() -> Setup {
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
    core.ext_agent_save(&owner, fake_spec("fake"))
        .await
        .unwrap();
    core.ext_agent_set_repo_trusted(&owner, company.id, "repo-1", true)
        .await
        .unwrap();
    let root = dir.path().join("worktrees");
    std::fs::create_dir_all(&root).unwrap();
    let wt = worktree(&root).path().to_path_buf();
    Setup {
        core,
        owner,
        company: company.id,
        ada,
        root,
        wt,
        _dir: dir,
    }
}

impl Setup {
    fn input(&self, employee: EmployeeId) -> ExtRunInput {
        ExtRunInput {
            company: self.company,
            employee,
            launch_ref: "t1".into(),
            repository: "repo-1".into(),
            own_folder: None,
            spec_id: "fake".into(),
            worktree: Worktree::open(&self.wt, &self.root).unwrap(),
            prompt: "add hello".into(),
            base_ref: Some("base".into()),
            permissions: None,
        }
    }

    async fn cap(&self, scope: Scope, limit: Limit) {
        self.core
            .budget
            .set_cap(scope, Period::Monthly, limit, &self.owner)
            .await
            .unwrap();
    }

    async fn nothing_started(&self) {
        assert!(
            self.core.ext_agent_approvals().await.unwrap().is_empty(),
            "the owner was not asked"
        );
        assert!(!self.wt.join("hello.txt").exists(), "the CLI never ran");
    }
}

#[tokio::test]
async fn a_capped_company_refuses_a_cli_run_before_the_process_starts() {
    let s = setup().await;
    s.cap(
        Scope::company(s.company),
        Limit::Money {
            amount: Money::usd_cents(1_000).unwrap(),
        },
    )
    .await;
    // A run's cost is unknown, and unknown cost is not allowed by default.
    match s.core.ext_agent_run(s.input(s.ada)).await.unwrap() {
        RunOutcome::OverBudget {
            reason, unchecked, ..
        } => {
            assert!(!unchecked);
            assert!(!reason.is_empty());
        }
        other => panic!("expected a spending stop, got {other:?}"),
    }
    s.nothing_started().await;

    // Once the owner allows usage with no known price, it goes on as before.
    s.core
        .budget
        .set_allow_unpriced(s.company, true, &s.owner)
        .await
        .unwrap();
    assert!(matches!(
        s.core.ext_agent_run(s.input(s.ada)).await.unwrap(),
        RunOutcome::NeedsApproval { .. }
    ));
}

#[tokio::test]
async fn under_a_token_limit_a_cli_without_a_run_limit_does_not_start() {
    let s = setup().await;
    let bob = s
        .core
        .org
        .hire_employee(NewEmployee::new(
            s.company,
            "Bob",
            "Developer",
            RoleKind::Specialist,
        ))
        .await
        .unwrap()
        .id;
    // Another employee's limit is not Ada's.
    s.cap(
        Scope {
            company: s.company,
            employee: Some(bob),
        },
        Limit::Tokens { tokens: 1_000_000 },
    )
    .await;
    assert!(matches!(
        s.core.ext_agent_run(s.input(s.ada)).await.unwrap(),
        RunOutcome::NeedsApproval { .. }
    ));
    let asked = s.core.ext_agent_approvals().await.unwrap();
    s.core
        .ext_agent_decide(&s.owner, &asked[0].id, false)
        .await
        .unwrap();

    s.cap(
        Scope::company(s.company),
        Limit::Tokens { tokens: 1_000_000 },
    )
    .await;
    match s.core.ext_agent_run(s.input(s.ada)).await.unwrap() {
        RunOutcome::NoRunLimit { reason } => {
            assert!(reason.contains("token limit"), "{reason}");
        }
        other => panic!("expected a refusal, got {other:?}"),
    }
    assert!(!s.wt.join("hello.txt").exists(), "the CLI never ran");
}

/// A task that waits for the owner's answer to its spend check-in makes no
/// unattended model call until the owner says "keep going". A CLI run of that
/// task is no different, whether or not the company has a spending limit.
#[tokio::test]
async fn a_task_waiting_on_its_spend_check_in_starts_no_cli_run() {
    let s = setup().await;
    let task = s
        .core
        .owner_tasks()
        .create_task(aai_tasks::NewTask::new(s.company, "Add hello"))
        .await
        .unwrap()
        .id;
    s.core
        .budget
        .set_check_in_amount(s.company, Some(Money::usd_cents(100).unwrap()), &s.owner)
        .await
        .unwrap();
    // The task passed the amount and asked; nobody has answered yet.
    sqlx::query(
        "INSERT INTO spend_check_ins
            (task_id, company_id, amount_micros, spent_micros, unpriced_requests, asked_at)
         VALUES (?, ?, 1000000, 2000000, 0, ?)",
    )
    .bind(task.to_string())
    .bind(s.company.to_string())
    .bind(aai_storage::ts(chrono::Utc::now()))
    .execute(s.core.db.pool())
    .await
    .unwrap();
    let mut input = s.input(s.ada);
    input.launch_ref = task.to_string();
    match s.core.ext_agent_run(input).await.unwrap() {
        RunOutcome::OverBudget {
            reason, unchecked, ..
        } => {
            assert!(!unchecked);
            assert!(!reason.is_empty());
        }
        other => panic!("expected the check-in to hold the run, got {other:?}"),
    }
    s.nothing_started().await;
}
