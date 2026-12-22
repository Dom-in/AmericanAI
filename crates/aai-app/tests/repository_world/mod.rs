//! A fresh profile driven only through what the desktop app can do, with a
//! local bare repository to connect and the fake Claude Code, which obeys the
//! flags it is started with, as the outside agent.
#![allow(dead_code)] // each test binary uses its own part

use aai_app::AppCore;
use aai_app::ext_agents::ExtAgentRepo;
use aai_app::repos::sync::SettingsPatch;
use aai_app::repos::{ConnectRepositoryInput, RepositoryAssignment};
use aai_core::id::{CompanyId, EmployeeId, ProjectId, TaskId};
use aai_core::{ApprovalPolicy, CoreError};
use aai_extagent::{
    Allowance, AuthConfig, AuthMode, ExternalAgentSpec, OutputFormat, PERM_CHANGE_FILES,
    PERM_EXTERNAL_AGENT, PromptDelivery, RunStyle, presets,
};
use aai_gateway::*;
use aai_git::RepositoryId;
use aai_git::local::{GitCli, Identity, PushOptions};
use aai_org::{CompanyPatch, NewCompany, NewEmployee, RoleKind};
use aai_security::Actor;
use aai_tasks::{NewProject, NewTask, TaskStatus};
use serde_json::json;
use std::sync::Arc;
use std::time::Duration;

const FAKE: &str = env!("CARGO_BIN_EXE_aai-app-fake-cli");
const WAIT: Duration = Duration::from_secs(60);

/// The fake program in `dir`, under the name `stem`.
pub fn program_as(dir: &std::path::Path, stem: &str) -> std::path::PathBuf {
    std::fs::create_dir_all(dir).unwrap();
    let exe = dir.join(format!("{stem}{}", std::env::consts::EXE_SUFFIX));
    if std::fs::hard_link(FAKE, &exe).is_err() {
        std::fs::copy(FAKE, &exe).unwrap();
    }
    exe
}

/// What the app offers as "Claude Code", with the fake one in its place.
pub fn claude_code(dir: &std::path::Path) -> ExternalAgentSpec {
    let exe = program_as(dir, "claude");
    let mut s = presets::claude_code_subscription();
    s.executable = exe.to_string_lossy().into_owned();
    s
}

/// Another program, which asks nobody.
pub fn spec() -> ExternalAgentSpec {
    ExternalAgentSpec {
        id: "fake".into(),
        display_name: "Fake agent".into(),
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
        account_dir: None,
        account_of: None,
    }
}

pub struct World {
    pub core: AppCore,
    pub owner: Actor,
    pub authority: aai_security::SessionAuthority,
    pub mock: MockProvider,
    /// The bare repository to connect.
    pub url: String,
    pub dir: tempfile::TempDir,
}

/// A fresh profile with one model account and nothing else. `None` when git
/// is not installed.
pub async fn world() -> Option<World> {
    world_with(None).await
}

/// [`world`] with the app lock on (the owner has a password), so that an
/// admin can sign in too.
pub async fn locked_world() -> Option<World> {
    world_with(Some(OWNERS_PASSWORD)).await
}

const OWNERS_PASSWORD: &str = "Owner-long-Passw0rd";

async fn world_with(password: Option<&str>) -> Option<World> {
    let dir = tempfile::tempdir().unwrap();
    let git = GitCli::new().hermetic(dir.path().join("no-gitconfig"));
    if git.version().await.is_err() {
        eprintln!("SKIPPED: git is not installed");
        return None;
    }
    let bare = dir.path().join("origin.git");
    git.init_bare(&bare, "main").await.unwrap();
    let seed = git.init(&dir.path().join("seed"), "main").await.unwrap();
    std::fs::write(seed.dir().join("README.md"), "# Site\n").unwrap();
    seed.add_all().await.unwrap();
    seed.commit("initial", &Identity::new("t", "t@example.com"))
        .await
        .unwrap();
    let url = bare.to_string_lossy().into_owned();
    seed.add_remote("origin", &url).await.unwrap();
    seed.push("origin", "main", &PushOptions::default())
        .await
        .unwrap();

    let core = AppCore::open_in_memory_at(&dir.path().join("ws"))
        .await
        .unwrap();
    let authority = core.security.take_session_authority().unwrap();
    let owner = match password {
        None => {
            authority.bootstrap_owner("Owner", None).await.unwrap();
            authority.start_unlocked_session().await.unwrap().0.actor()
        }
        Some(p) => {
            let credential = aai_security::NewCredential::password(p);
            let boot = authority
                .bootstrap_owner("Owner", Some(credential))
                .await
                .unwrap();
            let secret = aai_security::Secret::new(p.to_string());
            authority
                .login(boot.owner.id, &secret)
                .await
                .unwrap()
                .0
                .actor()
        }
    };
    let mock = MockProvider::new(&["m"]);
    let account = core
        .gateway
        .add_account(NewAccount {
            provider: ProviderKind::Mock,
            display_name: "Main".into(),
            base_url: None,
            api_key: None,
            account_group: None,
            priority: Some(1),
            monthly_limit_usd: None,
        })
        .await
        .unwrap();
    core.gateway
        .install_provider(account.id, Arc::new(mock.clone()));
    core.gateway.discover_models(account.id).await.unwrap();
    core.ext_agent_save(&owner, claude_code(dir.path()))
        .await
        .unwrap();
    Some(World {
        core,
        owner,
        authority,
        mock,
        url,
        dir,
    })
}

impl World {
    /// A signed-in admin, who is not the owner (in a [`locked_world`]).
    pub async fn admin(&self) -> Actor {
        use aai_security::{CompanyScope, NewCredential, NewUser, Role, Secret};
        let password = "Max-long-Passw0rd";
        let user = self
            .core
            .security
            .create_user(
                &self.owner,
                NewUser {
                    display_name: "Max".into(),
                    role: Role::Admin,
                    scope: CompanyScope::All,
                    credential: NewCredential::password(password),
                },
            )
            .await
            .unwrap();
        self.authority
            .login(user.id, &Secret::new(password.to_string()))
            .await
            .unwrap()
            .0
            .actor()
    }

    pub async fn company(&self, name: &str) -> CompanyId {
        let company = self
            .core
            .admin_create_company(&self.owner, NewCompany::named(name))
            .await
            .unwrap();
        let mut policy = company.policy.clone();
        for tool in [PERM_EXTERNAL_AGENT, "git"] {
            if !policy.allowed_tools.iter().any(|t| t == tool) {
                policy.allowed_tools.push(tool.into());
            }
        }
        policy.approval_policy = ApprovalPolicy::AllowWithinLimits;
        let patch = CompanyPatch {
            policy: Some(policy),
            ..Default::default()
        };
        self.core
            .admin_update_company(&self.owner, company.id, patch)
            .await
            .unwrap();
        company.id
    }

    pub async fn project(&self, company: CompanyId, name: &str) -> ProjectId {
        self.core
            .owner_tasks()
            .create_project(NewProject::new(company, name))
            .await
            .unwrap()
            .id
    }

    /// Connected, and employees may work in it.
    pub async fn connect(
        &self,
        name: &str,
        company_id: Option<CompanyId>,
        project_id: Option<ProjectId>,
    ) -> RepositoryId {
        let id = self.connect_closed(name, company_id, project_id).await;
        self.let_employees_work(id).await;
        id
    }

    /// "Let employees work here".
    pub async fn let_employees_work(&self, repo: RepositoryId) {
        let patch = SettingsPatch {
            selected_for_agents: Some(true),
            ..Default::default()
        };
        self.core
            .repo_sync_settings_set(&self.owner, &repo.to_string(), patch)
            .await
            .unwrap();
    }

    /// As the connect dialog leaves it.
    pub async fn connect_closed(
        &self,
        name: &str,
        company_id: Option<CompanyId>,
        project_id: Option<ProjectId>,
    ) -> RepositoryId {
        self.core
            .connect_repository(
                &self.owner,
                ConnectRepositoryInput {
                    account_id: None,
                    owner: "acme".into(),
                    name: name.into(),
                    local_path: self.dir.path().join("clones").join(name),
                    clone_url: Some(self.url.clone()),
                    open_pull_requests: None,
                    company_id,
                    project_id,
                },
            )
            .await
            .unwrap()
            .repository
            .id
    }

    pub async fn assign(&self, repo: RepositoryId, company: CompanyId) -> RepositoryAssignment {
        self.core
            .repository_assign(&self.owner, repo, company, None)
            .await
            .unwrap()
    }

    pub async fn hire(&self, company: CompanyId, name: &str, tools: &[&str]) -> EmployeeId {
        let mut e = NewEmployee::new(company, name, "Developer", RoleKind::Specialist);
        e.profile.tool_permissions = tools.iter().map(|t| t.to_string()).collect();
        self.core
            .admin_hire_employee(&self.owner, e)
            .await
            .unwrap()
            .id
    }

    pub async fn outside_agent(&self, company: CompanyId, name: &str) -> EmployeeId {
        self.on_claude(company, name, &[PERM_EXTERNAL_AGENT, PERM_CHANGE_FILES])
            .await
    }

    pub async fn on_claude(&self, company: CompanyId, name: &str, tools: &[&str]) -> EmployeeId {
        let id = self.hire(company, name, tools).await;
        self.core
            .ext_agent_set_staffing(&self.owner, id, Some("claude-code"))
            .await
            .unwrap();
        id
    }

    /// As the "New task" form does.
    pub async fn task(
        &self,
        company: CompanyId,
        project: Option<ProjectId>,
        who: EmployeeId,
    ) -> TaskId {
        self.task_named("Greet the visitors", company, project, who)
            .await
    }

    pub async fn task_named(
        &self,
        title: &str,
        company: CompanyId,
        project: Option<ProjectId>,
        who: EmployeeId,
    ) -> TaskId {
        self.task_saying(title, "", company, project, who).await
    }

    pub async fn task_saying(
        &self,
        title: &str,
        description: &str,
        company: CompanyId,
        project: Option<ProjectId>,
        who: EmployeeId,
    ) -> TaskId {
        let mut new = NewTask::new(company, title);
        new.description = description.into();
        new.project = project;
        new.status = Some(TaskStatus::Ready);
        let t = self.core.owner_tasks().create_task(new).await.unwrap();
        self.core.owner_tasks().assign(t.id, who).await.unwrap();
        t.id
    }

    pub async fn work(&self, task: TaskId) -> TaskStatus {
        self.core.start_task_work(task).await.unwrap();
        self.settled(task).await
    }

    pub async fn settled(&self, task: TaskId) -> TaskStatus {
        assert!(self.core.wait_for_idle(WAIT).await, "work did not settle");
        self.core.tasks.get_task(task).await.unwrap().status
    }

    pub async fn trust(&self, company: CompanyId, repo: RepositoryId) {
        self.core
            .ext_agent_set_repo_trusted(&self.owner, company, &repo.to_string(), true)
            .await
            .unwrap();
    }

    /// The owner says yes to the first launch, and the work goes on.
    pub async fn approve_launch(&self, task: TaskId) -> TaskStatus {
        let asked = self.core.ext_agent_approvals().await.unwrap();
        assert_eq!(asked.len(), 1, "{:?}", self.reason(task).await);
        self.core
            .ext_agent_decide(&self.owner, &asked[0].id, true)
            .await
            .unwrap();
        let status = self.settled(task).await;
        if status != TaskStatus::Waiting {
            return status;
        }
        // The worker that asked goes on by itself when the answer comes while
        // it is still ending; otherwise the screen starts the task.
        match self.core.start_task_work(task).await {
            Ok(_) | Err(CoreError::Conflict(_)) => self.settled(task).await,
            Err(e) => panic!("{e}"),
        }
    }

    pub async fn reason(&self, task: TaskId) -> serde_json::Value {
        let runs = self.core.engine.store().list_for_task(task).await.unwrap();
        let line = self
            .core
            .run_status(&self.owner, runs.last().unwrap().id)
            .await
            .unwrap();
        json!(line.reason)
    }

    pub async fn repos_of(&self, company: CompanyId) -> Vec<ExtAgentRepo> {
        self.core.ext_agent_repos(company).await.unwrap()
    }
}

pub fn call(name: &str, args: serde_json::Value) -> MockStep {
    MockStep::Respond(ChatResponse {
        model: "m".into(),
        message: Message {
            role: Role::Assistant,
            content: vec![ContentPart::ToolCall {
                id: format!("c-{name}"),
                name: name.into(),
                arguments: args,
            }],
        },
        stop_reason: StopReason::ToolUse,
        usage: Usage {
            input_tokens: Some(1),
            output_tokens: Some(1),
            ..Default::default()
        },
    })
}
