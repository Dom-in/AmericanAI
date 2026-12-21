//! Fixture: a company with a project whose repository (a clone of a temp
//! bare origin, hermetic git config) is connected to it, and the real
//! dispatcher -> engine -> RegistryTools -> registry path, with the builtins,
//! memory, task and per-company git tools registered by
//! `register_workforce_tools`. The model is the gateway's scripted mock.
#![allow(dead_code)]

use aai_core::EventBus;
use aai_core::id::{CompanyId, EmployeeId, ProjectId, TaskId};
use aai_gateway::*;
use aai_git::local::{CloneOptions, PushOptions};
use aai_git::provider::MergeStrategy;
use aai_git::service::NewConnectedRepo;
use aai_git::{
    DefaultProviderFactory, GitCli, GitService, Identity, MemoryTokenStore, PrMode, RepoPolicy,
    Templates,
};
use aai_memory::MemoryService;
use aai_org::{NewCompany, NewEmployee, OrgService, RoleKind};
use aai_router::Router;
use aai_runtime::{Engine, EngineConfig, Run};
use aai_storage::Db;
use aai_tasks::{NewProject, NewTask, TaskService, TaskStatus};
use aai_toolkit::ToolkitServices;
use aai_tools::{BuiltinConfig, ToolRegistry};
use aai_workforce::*;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

pub struct World {
    pub db: Db,
    pub tasks: TaskService,
    pub org: OrgService,
    pub dispatcher: Dispatcher,
    pub registry: Arc<ToolRegistry>,
    pub registered: Vec<String>,
    pub mock: MockProvider,
    pub company: CompanyId,
    pub project: ProjectId,
    pub cli: GitCli,
    pub origin: PathBuf,
    /// Company workspaces live here.
    pub dir: tempfile::TempDir,
    /// Origin, seed and the connected clone (outside every workspace).
    pub repos: tempfile::TempDir,
}

/// A bare origin with one commit on main, and a clone of it named `widgets`.
async fn repositories(repos: &std::path::Path) -> (GitCli, PathBuf, PathBuf) {
    let cli = GitCli::new().hermetic(repos.join("gitconfig"));
    let origin = repos.join("origin.git");
    cli.init_bare(&origin, "main").await.unwrap();
    let seed = cli.init(&repos.join("seed"), "main").await.unwrap();
    std::fs::write(seed.dir().join("README.md"), "# Widgets\n").unwrap();
    seed.add_all().await.unwrap();
    seed.commit(
        "Initial commit",
        &Identity::new("Seed", "seed@example.invalid"),
    )
    .await
    .unwrap();
    seed.add_remote("origin", &origin.to_string_lossy())
        .await
        .unwrap();
    seed.push("origin", "main", &PushOptions::default())
        .await
        .unwrap();
    let clone = repos.join("widgets");
    cli.clone_repo(
        &origin.to_string_lossy(),
        &clone,
        &CloneOptions {
            branch: None,
            depth: None,
            auth: None,
        },
    )
    .await
    .unwrap();
    (cli, origin, clone)
}

pub async fn world() -> World {
    let db = Db::open_in_memory().await.unwrap();
    let bus = EventBus::new(4096);
    let gw = Gateway::new(&db, Arc::new(MemorySecretStore::default()), bus.clone());
    let router = Router::new(&db, gw.clone(), bus.clone());
    let org = OrgService::new(db.clone(), bus.clone());
    let tasks = TaskService::new(db.clone(), bus.clone());
    let dir = tempfile::tempdir().unwrap();
    let repos = tempfile::tempdir().unwrap();
    let (cli, origin, clone) = repositories(repos.path()).await;

    let tokens = Arc::new(MemoryTokenStore::default());
    let providers = Arc::new(DefaultProviderFactory::new(tokens.clone()).unwrap());
    let git_service = GitService::new(&db, tokens, providers, cli.clone());

    let mut toolkit = ToolkitServices::new(db.clone());
    toolkit.memory = Some(MemoryService::new(&db));
    toolkit.tasks = Some(tasks.clone());
    let services = WorkforceToolServices {
        builtins: BuiltinConfig::default(),
        toolkit,
        git: Some(CompanyGit::new(
            db.clone(),
            git_service.clone(),
            cli.clone(),
            dir.path(),
        )),
    };
    let mut registry = ToolRegistry::new(db.pool().clone()).with_events(bus.clone());
    let registered = register_workforce_tools(&mut registry, services).unwrap();
    let registry = Arc::new(registry);
    let tools = Arc::new(RegistryTools::new(
        registry.clone(),
        org.clone(),
        dir.path(),
        Arc::new(AtomicBool::new(false)),
    ));

    let engine = Engine::new(
        &db,
        bus.clone(),
        Arc::new(RoutedModels::new(&db, router)),
        tools.clone(),
        Arc::new(|_: &Run| None::<String>),
        EngineConfig::default(),
    );
    let dispatcher = Dispatcher::new(tasks.clone(), engine, Arc::new(OrgStaff::new(org.clone())))
        .with_preparer(tools);

    let mock = MockProvider::new(&["m"]);
    let acc = gw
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
    gw.install_provider(acc.id, Arc::new(mock.clone()));
    gw.discover_models(acc.id).await.unwrap();

    let company = org
        .create_company(NewCompany::named("Studio"))
        .await
        .unwrap()
        .id;
    let project = tasks
        .create_project(NewProject::new(company, "Widgets"))
        .await
        .unwrap()
        .id;
    git_service
        .connect_repository(NewConnectedRepo {
            account_id: None,
            company_id: None,
            project_id: Some(project),
            owner: "studio".into(),
            name: "widgets".into(),
            default_branch: Some("main".into()),
            local_path: Some(clone),
            pr_mode: PrMode::Manual,
            merge_strategy: MergeStrategy::default(),
            policy: RepoPolicy::default(),
            templates: Templates::default(),
        })
        .await
        .unwrap();
    World {
        db,
        tasks,
        org,
        dispatcher,
        registry,
        registered,
        mock,
        company,
        project,
        cli,
        origin,
        dir,
        repos,
    }
}

impl World {
    pub async fn employee(&self, tools: &[&str]) -> EmployeeId {
        let mut e = NewEmployee::new(
            self.company,
            "Ada Lovelace",
            "Developer",
            RoleKind::Specialist,
        );
        e.profile.tool_permissions = tools.iter().map(|t| t.to_string()).collect();
        self.org.hire_employee(e).await.unwrap().id
    }

    pub async fn task_for(&self, who: EmployeeId) -> TaskId {
        let mut new = NewTask::new(self.company, "Write the release notes");
        new.project = Some(self.project);
        new.status = Some(TaskStatus::Ready);
        let t = self.tasks.create_task(new).await.unwrap();
        self.tasks.assign(t.id, who).await.unwrap();
        t.id
    }

    /// The company workspace the fs.* tools are confined to.
    pub fn workspace(&self) -> PathBuf {
        company_workspace(self.dir.path(), Some(self.company))
    }

    /// Model-facing tool names offered in the n-th model request.
    pub fn offered(&self, n: usize) -> Vec<String> {
        self.mock.requests()[n]
            .tools
            .iter()
            .map(|t| t.name.clone())
            .collect()
    }

    /// Tool results visible to the model in the n-th request.
    pub fn results(&self, n: usize) -> String {
        tool_result_text(&self.mock.requests()[n])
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

pub fn tool_result_text(req: &ChatRequest) -> String {
    req.messages
        .iter()
        .flat_map(|m| m.content.iter())
        .filter_map(|p| match p {
            ContentPart::ToolResult { content, .. } => Some(format!("{content:?}\n")),
            _ => None,
        })
        .collect()
}
