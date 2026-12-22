//! Permission requests of an Agent Client Protocol agent, end to end: the
//! fake agent asks, the question is a held call among all other approvals,
//! and only a person's yes lets it go on. No vendor program is involved.

use aai_app::AppCore;
use aai_app::ext_agents::{ExtRunInput, PERMISSION_TOOL};
use aai_core::ApprovalPolicy;
use aai_core::id::EmployeeId;
use aai_extagent::{
    Allowance, AuthConfig, AuthMode, ExternalAgentSpec, ExternalRunReport, OutputFormat,
    PERM_CHANGE_FILES, PERM_EXTERNAL_AGENT, PromptDelivery, RunOutcome, RunStyle, Worktree,
};
use aai_org::{CompanyPatch, NewCompany, NewEmployee, RoleKind};
use aai_runtime::{AgentIdentity, ModelNeeds, Run, StartRun};
use aai_security::Actor;
use aai_tasks::NewTask;
use aai_tools::{ApprovalRequest, ApprovalStatus};
use aai_workforce::AUTOMATION_ORIGIN_PREFIX;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

const FAKE: &str = env!("CARGO_BIN_EXE_aai-app-fake-cli");

fn spec() -> ExternalAgentSpec {
    ExternalAgentSpec {
        id: "fake".into(),
        display_name: "Fake agent".into(),
        executable: FAKE.into(),
        args: vec!["acp".into(), "ask".into()],
        prompt_delivery: PromptDelivery::Protocol,
        output_format: OutputFormat::AgentClientProtocol,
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
            login: None,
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
    let ok = Command::new("git")
        .args([
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@example.com",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .current_dir(dir)
        .status()
        .unwrap();
    assert!(ok.success(), "git {args:?}");
}

struct World {
    core: AppCore,
    owner: Actor,
    company: aai_core::id::CompanyId,
    ada: EmployeeId,
    root: PathBuf,
    _dir: tempfile::TempDir,
}

/// An employee who may use the agent, in a trusted repository, with the
/// launch already approved. The loosest approval policy on purpose.
async fn world() -> World {
    let dir = tempfile::tempdir().unwrap();
    let core = AppCore::open_in_memory_at(&dir.path().join("ws"))
        .await
        .unwrap();
    let authority = core.security.take_session_authority().unwrap();
    authority.bootstrap_owner("Owner", None).await.unwrap();
    let owner = authority.start_unlocked_session().await.unwrap().0.actor();
    let company = core
        .org
        .create_company(NewCompany::named("Studio"))
        .await
        .unwrap();
    let mut policy = company.policy.clone();
    policy.allowed_tools.push(PERM_EXTERNAL_AGENT.into());
    policy.approval_policy = ApprovalPolicy::AllowWithinLimits;
    let patch = CompanyPatch {
        policy: Some(policy),
        ..Default::default()
    };
    core.org.update_company(company.id, patch).await.unwrap();
    let mut hire = NewEmployee::new(company.id, "Ada", "Developer", RoleKind::Specialist);
    hire.profile.tool_permissions = vec![PERM_EXTERNAL_AGENT.into(), PERM_CHANGE_FILES.into()];
    let ada = core.org.hire_employee(hire).await.unwrap().id;
    core.ext_agent_save(&owner, spec()).await.unwrap();
    core.ext_agent_set_repo_trusted(&owner, company.id, "repo-1", true)
        .await
        .unwrap();

    let root = dir.path().join("worktrees");
    let wt = root.join("w1");
    std::fs::create_dir_all(&wt).unwrap();
    git(&wt, &["init", "-q"]);
    std::fs::write(wt.join("README.md"), "hello\n").unwrap();
    git(&wt, &["add", "README.md"]);
    git(&wt, &["commit", "-q", "-m", "init"]);
    git(&wt, &["branch", "base"]);

    let w = World {
        core,
        owner,
        company: company.id,
        ada,
        root,
        _dir: dir,
    };
    let run = w.start_run("").await;
    match w.launch(&run).await {
        RunOutcome::NeedsApproval { request } => {
            w.core
                .ext_agent_decide(&w.owner, &request.id, true)
                .await
                .unwrap();
        }
        other => panic!("the first launch needs the owner, got {other:?}"),
    }
    w
}

impl World {
    async fn start_run(&self, description: &str) -> Run {
        let mut task = NewTask::new(self.company, "Publish the site");
        task.description = description.into();
        let task = self.core.owner_tasks().create_task(task).await.unwrap();
        self.core
            .engine
            .start(StartRun {
                employee_id: self.ada,
                company_id: Some(self.company),
                task_id: Some(task.id),
                objective: "publish".into(),
                identity: AgentIdentity {
                    name: "Ada".into(),
                    title: "Developer".into(),
                    instructions: String::new(),
                },
                needs: ModelNeeds::default(),
            })
            .await
            .unwrap()
    }

    async fn launch(&self, run: &Run) -> RunOutcome {
        self.try_launch(run).await.unwrap()
    }

    async fn try_launch(&self, run: &Run) -> aai_core::CoreResult<RunOutcome> {
        let path = self.root.join("w1");
        let permissions = self
            .core
            .ext_run_permissions(run, self.company, "fake", &path)
            .await
            .unwrap();
        self.core
            .ext_agent_run(ExtRunInput {
                company: self.company,
                employee: self.ada,
                launch_ref: run.id.to_string(),
                repository: "repo-1".into(),
                own_folder: None,
                spec_id: "fake".into(),
                worktree: Worktree::open(&path, &self.root).unwrap(),
                prompt: "publish".into(),
                base_ref: Some("base".into()),
                permissions: Some(permissions),
            })
            .await
    }

    /// Wait until the agent's question is on the owner's list.
    async fn question(&self) -> ApprovalRequest {
        for _ in 0..600 {
            let mut pending = self.core.approvals_pending(None).await.unwrap();
            if let Some(v) = pending.pop() {
                assert!(pending.is_empty(), "one question");
                return v.request;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("the question never reached the owner");
    }

    fn deployed(&self) -> bool {
        self.root.join("w1").join("deployed.txt").exists()
    }
}

fn report(o: RunOutcome) -> ExternalRunReport {
    match o {
        RunOutcome::Finished(r) => *r,
        other => panic!("expected a finished run, got {other:?}"),
    }
}

#[tokio::test]
async fn the_owner_sees_the_question_and_yes_lets_it_go_on_once() {
    let w = world().await;
    let run = w.start_run("").await;
    let (done, ()) = tokio::join!(w.launch(&run), async {
        let q = w.question().await;
        assert_eq!(q.tool, PERMISSION_TOOL);
        assert_eq!(q.run_id, run.id);
        assert_eq!(q.task_id, run.task_id);
        assert_eq!(q.arguments["command"], "deploy --prod");
        assert!(q.summary.starts_with("Fake agent asks to run a command"));
        // Held although the company allows everything within limits, and
        // never open to a lasting grant.
        let options = w.core.grant_options(q.id).await.unwrap();
        assert!(!options.can_always_allow && !options.can_allow_for_run);
        // An employee cannot answer.
        assert!(
            w.core
                .approve_tool_call(&Actor::Employee(w.ada), q.id, None)
                .await
                .is_err()
        );
        assert!(!w.deployed(), "nothing happens while the question is open");
        let out = w
            .core
            .approve_tool_call(&w.owner, q.id, None)
            .await
            .unwrap();
        assert_eq!(out.request.status, ApprovalStatus::Executed);
        assert_eq!(out.request.outcome.as_deref(), Some("success"));
    });
    let r = report(done);
    assert_eq!(
        r.final_text.as_deref(),
        Some("answer was selected:opt-once")
    );
    assert!(r.succeeded() && w.deployed());
}

#[tokio::test]
async fn no_means_no_and_work_nobody_watches_is_not_asked_about() {
    let w = world().await;
    let run = w.start_run("").await;
    let (done, ()) = tokio::join!(w.launch(&run), async {
        let q = w.question().await;
        w.core
            .reject_tool_call(&w.owner, q.id, Some("not today".into()))
            .await
            .unwrap();
    });
    assert_eq!(
        report(done).final_text.as_deref(),
        Some("answer was selected:opt-no")
    );
    assert!(!w.deployed());

    // Started by an automation: nobody is there to answer, so it is told no
    // at once instead of waiting.
    let origin = format!(
        "Created by automation \"Nightly\" ({AUTOMATION_ORIGIN_PREFIX}{}?run=r&depth=1).",
        uuid::Uuid::now_v7()
    );
    let run = w.start_run(&origin).await;
    assert_eq!(
        report(w.launch(&run).await).final_text.as_deref(),
        Some("answer was selected:opt-no")
    );
    assert!(w.core.approvals_pending(None).await.unwrap().is_empty());
    assert!(!w.deployed());
}

#[tokio::test]
async fn the_emergency_stop_kills_the_agent_and_takes_its_question_away() {
    let w = world().await;
    let run = w.start_run("").await;
    let (ended, id) = tokio::join!(w.try_launch(&run), async {
        let q = w.question().await;
        w.core.set_emergency_stop(true).await.unwrap();
        q.id
    });
    assert!(ended.is_err(), "{ended:?}");
    assert!(!w.deployed());
    let q = w.core.tools.approvals().get(id).await.unwrap().unwrap();
    assert_eq!(q.status, ApprovalStatus::Rejected);
    assert_eq!(q.decided_by.as_deref(), Some("system"));
    w.core.set_emergency_stop(false).await.unwrap();
}

#[tokio::test]
async fn a_model_cannot_use_the_permission_tool_itself() {
    let w = world().await;
    let run = w.start_run("").await;
    let ctx =
        aai_tools::ToolContext::new(run.id, w.ada, aai_tools::Workspace::new(&w.root).unwrap())
            .with_permissions([PERM_EXTERNAL_AGENT].into_iter().collect());
    let args = serde_json::json!({ "request": "made-up", "agent": "x", "kind": "read",
                                   "title": "let me" });
    let r = w.core.tools.invoke(&ctx, PERMISSION_TOOL, args).await;
    assert_eq!(r.status, aai_tools::ToolStatus::Denied);
    assert!(w.core.approvals_pending(None).await.unwrap().is_empty());
}
