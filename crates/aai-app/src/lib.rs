//! AmericanAI composition root.
//!
//! [`AppCore`] wires the subsystems together. The desktop app, the Bridge
//! service and integration tests all construct one of these; none of them
//! reach into subsystems' internals.

// A test-profile build changes where secrets go and what the app may find;
// it is for debug builds only and must never reach a release.
#[cfg(all(feature = "test-profile", not(debug_assertions)))]
compile_error!("test-profile is for debug builds only; a release must never contain it");

pub mod activity;
mod adapters;
pub mod admin;
pub mod analytics;
pub mod assistant;
pub mod attachments;
pub mod audit;
pub mod automations;
pub mod autopilot;
pub mod backups;
pub mod boss_app;
mod boss_planner;
pub mod bridge;
pub mod chat;
pub mod checkup;
pub mod cli_chat;
pub mod company_delete;
mod company_scope;
mod company_writes;
pub mod context_meter;
mod context_shaping;
pub mod conversations;
pub mod dev_workspaces;
pub mod discord_bot;
pub mod draft_cards;
pub mod emergency_stop;
pub mod employee_memory;
pub mod extensions;
pub mod file_library;
pub mod goals;
mod grant_check;
pub mod grant_choices;
pub mod handbook;
pub mod knowledge;
pub mod last_looked;
pub mod learned;
pub mod learning;
pub mod local;
pub mod local_detect;
pub mod merged_done;
pub mod model_probe;
pub mod models;
pub mod outcomes;
mod planner_adapters;
pub mod planning;
pub mod preferences;
pub mod projects;
pub mod questions;
pub mod quit;
pub mod reports;
pub mod resources;
mod restore;
pub mod review_inbox;
pub mod reviews;
pub mod rewind;
mod run_access;
pub mod save_as;
mod scoped_reads;
pub mod search;
pub mod spend_check_in;
pub mod steer;
pub mod suggested_work;
pub mod team;
pub mod team_chat;
mod undo_snapshots;
pub mod views;
pub mod work;
// Integration modules (docs/development/INTEGRATION_PLAN.md §8). `background`
// is Batch A's; the others are declared here so Batches B, C and D fill them
// without editing this file's module list.
pub mod background;
pub mod catalog;
pub mod change_audit;
pub mod company_settings;
pub mod ext_agents;
pub mod guard_settings;
pub mod helper_apps;
pub mod jobs;
pub mod left_assignee;
pub mod plan_first;
pub mod project_setup;
pub mod recovery;
pub mod repo_actions;
pub mod repos;
pub mod run_hooks;
pub mod run_report_hooks;
pub mod run_status;
pub mod run_trace;
pub mod run_wall;
pub mod safety;
mod secret_vault;
// v0.1.2: from one connected AI to the first chat.
pub mod simple_start;
pub mod staffing;
mod start_check;
pub mod storage_health;
pub mod task_cost;
pub mod test_runs;
pub mod thinking;
pub mod unasked;
pub mod undo_hooks;
pub mod update_posts;
pub mod voice;
// v0.1.1 (FG-10): overlap detection for parallel tasks.
pub mod overlap;
mod overlap_git;
mod overlap_tools;
pub mod review_throttle;
// v0.1.1: desktop toasts.
pub mod desktop_notify;
// v0.1.1: the owner's phone link.
pub mod phone_link;

pub use activity::{ActivityCursor, ActivityPage, ActivityQuery};
pub use analytics::{Bucket, UsagePoint};
pub use audit::AuditIntegrity;
pub use autopilot::{
    AutopilotGap, AutopilotHire, AutopilotLimits, AutopilotProgress, AutopilotRecord,
    AutopilotReport, AutopilotState, NotStarted,
};
pub use backups::{BackupEntry, BackupFolder, BackupStatus, ExportedBackup, StartupReport};
pub use chat::{CancelReason, TurnEvent, TurnRequest};
pub use company_scope::Readable;
pub use company_writes::Change;
pub use conversations::{
    Conversation, ConversationId, ConversationMessage, ConversationStore, ConversationThread,
    NewConversation, ReplyMeta, TurnError,
};
pub use local::LocalProbe;
pub use models::ModelEntry;
pub use planning::PlanApproval;
pub use preferences::{Accent, Preferences, Theme};
pub use projects::{NewProjectMilestone, ProjectRow, ProjectView};
pub use reports::{BuiltReport, ReportKind, ReportRequest};
pub use reviews::CriterionVerdict;
pub use views::{
    ApprovalView, Briefing, CompanyBrief, CompanyOverview, EmployeeProfileView, EmployeeRow,
    OrgView, RunDetail, RunSummary, TaskBrief, TaskView, WorkCounts,
};
pub use work::{
    ActiveWork, ApprovalOutcome, RecoveredRun, RecoveryReport, ResumeAttempt, WorkError,
    mock_script_from_json,
};

use aai_automation::AutomationService;
use aai_browser::{BrowserConfig, BrowserService};
use aai_comms::{CommsService, NotificationService};
use aai_core::{CoreError, CoreResult, EventBus, Refusal, RefusalCode};
use aai_gateway::{Gateway, MemorySecretStore, SecretStore};
use aai_git::{DefaultProviderFactory, GitCli, GitService};
use aai_mcp::McpManager;
use aai_memory::MemoryService;
use aai_org::OrgService;
use aai_planner::{PlannerConfig, PlannerService};
use aai_router::Router;
use aai_runtime::{Engine, EngineConfig};
use aai_security::SecurityService;
use aai_skills::SkillService;
use aai_storage::Db;
use aai_tasks::{Actor, TaskService};
use aai_toolkit::ToolkitServices;
use aai_tools::{BuiltinConfig, ToolRegistry};
use aai_workforce::{
    CompanyGit, Dispatcher, LearningPreparer, LessonRecorder, McpRegistration, McpToolset,
    OrgStaff, ProjectNotesPreparer, ProjectNotesStore, RegistryTools, SkillPreparer, TaskWorktrees,
    WorkforceActions, WorkforceToolServices, register_workforce_tools,
};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

const SETTING_INSTALLATION_ID: &str = "installation_id";

/// A random id created with the database and kept in it. It scopes this
/// database's entries in the credential store (see `adapters::security_keys`).
async fn installation_id(db: &Db) -> CoreResult<String> {
    if let Some(id) = db.settings().get::<String>(SETTING_INSTALLATION_ID).await? {
        return Ok(id);
    }
    let id = uuid::Uuid::now_v7().simple().to_string();
    db.settings().set(SETTING_INSTALLATION_ID, &id).await?;
    Ok(id)
}

/// The application, assembled. This is the only place subsystems are wired
/// together; construction order is: storage, bus, gateway, organisation and
/// tasks, router, tool registry, agent engine, dispatcher.
#[derive(Clone)]
pub struct AppCore {
    pub db: Db,
    pub bus: EventBus,
    pub gateway: Gateway,
    pub org: OrgService,
    /// The task engine, acting as the system. Owner actions go through [`AppCore::owner_tasks`].
    pub tasks: TaskService,
    pub router: Router,
    pub engine: Engine,
    pub dispatcher: Dispatcher,
    /// The tool registry: gatekeeper, approvals and audit log.
    pub tools: Arc<ToolRegistry>,
    pub notifications: NotificationService,
    /// Messages between the owner and employees (the same service the
    /// employees' `message.*` tools post through; see `team_chat`).
    pub comms: CommsService,
    /// The credentials stored in the app, and the hidden parts of held calls.
    vault: Arc<secret_vault::SecretVault>,
    /// Whose messages are being taken up right now (see `team_chat`).
    pub(crate) chat: team_chat::ChatState,
    /// Who may do what, and the audit trail. Human decisions (approvals) are
    /// checked here before they are applied. Its session authority is taken
    /// once by the desktop command layer; nothing that runs for an AI
    /// employee holds a session.
    pub security: SecurityService,
    /// CEO planning, without a model: each planning step attaches the model
    /// of the company's CEO (see `planning`).
    planner: PlannerService,
    /// The last verification of the audit trail (see `audit`).
    integrity: Arc<std::sync::Mutex<Option<audit::AuditIntegrity>>>,
    staff: OrgStaff,
    /// Each company works in its own folder.
    folders: aai_workforce::CompanyFolders,
    /// The one emergency-stop flag: chat turns, new task work, runs in flight
    /// and tool execution all read this same value.
    emergency_stop: Arc<AtomicBool>,
    /// Whether the stop is saved, and what keeps it in order (see `emergency_stop`).
    stop: Arc<emergency_stop::StopState>,
    /// Cancels employees' tool calls that are already running: all of them on
    /// the emergency stop, one run's on Stop.
    cancellation: aai_workforce::RunCancellation,
    /// Grant check for tool calls: runs get it through `RegistryTools`, and an
    /// owner-approved call still meets its hard-refused list.
    grant_check: Arc<dyn aai_tools::GrantCheck>,
    /// What a run of an employee is prepared with; the Permissions screen
    /// asks it for the same rules (see `unasked`).
    run_rules: Arc<RegistryTools>,
    /// Each run's network limit from its third-party skills (written by the
    /// skills preparer, read by run tools and by owner-approved calls; kept
    /// in the database, migration 0075).
    network_scopes: Arc<aai_workforce::RunNetworkScopes>,
    turns: chat::TurnRegistry,
    work: work::WorkState,
    /// Owner pauses as the work loop last saw them; the engine reads it between steps.
    pauses: aai_workforce::PauseBoard,
    /// Backups of the data folder; `None` for in-memory instances.
    backups: backups::SharedBackups,
    /// Lessons learned from reviews (see `learning`).
    learning: LessonRecorder,
    /// The automation engine (see `automations`). Started by the host with
    /// [`AppCore::start_automation`].
    pub automation: AutomationService,
    /// Configured MCP servers (see `extensions`).
    pub mcp: McpManager,
    /// The MCP tools registered for employees at start, and their gates.
    mcp_tools: McpToolset,
    /// What was registered at start; servers approved later need a restart.
    mcp_registration: Arc<McpRegistration>,
    /// Installed skill packages.
    pub skills: SkillService,
    /// The main assistant: the owner's one conversation that delegates to
    /// companies and reports back (see `assistant`).
    pub assistant: aai_assistant::Assistant,
    /// The owner behind the assistant's latest authorised request; plans it
    /// starts are requested by them.
    assistant_owner: Arc<std::sync::RwLock<Option<String>>>,
    /// The owner's extra "always ask" patterns for the destructive-command
    /// guard, shared with `shell.run` (see `guard_settings`).
    guard_extras: aai_tools::GuardExtras,

    // ---- integration (INTEGRATION_PLAN.md §2) ----------------------------
    /// The credential store the gateway, MCP and git tokens use.
    pub secrets: Arc<dyn SecretStore>,
    /// Git accounts and connected repositories (the same service the
    /// employees' git tools use).
    pub git: GitService,
    /// Git provider tokens, read from `secrets`.
    pub git_tokens: Arc<dyn aai_git::TokenStore>,
    /// The data folder (the parent of the workspaces folder; the temp folder
    /// for in-memory instances). Holds `undo/`.
    pub data_dir: PathBuf,
    /// Files attached to messages (see `attachments`).
    pub attachments: attachments::AttachmentStore,
    /// The owner's UTC offset at start, shared by budgets and the digest.
    pub owner_offset: chrono::FixedOffset,
    /// The model catalogue (aai-models).
    pub catalog: aai_models::CatalogStore,
    /// Tiers, eligibility, chains and boss setup (aai-staffing).
    pub staffing: aai_staffing::StaffingService,
    /// Job profiles (aai-jobs).
    pub jobs: aai_jobs::JobLibrary,
    /// Spending caps and incidents (aai-budget).
    pub budget: aai_budget::BudgetGate,
    /// Scoped approval grants (aai-security).
    pub grants: aai_security::GrantPolicy,
    /// Plan, then approve, then execute (aai-workforce `plan_gate`).
    pub plan_first: aai_workforce::PlanFirst,
    /// File snapshots and restores (aai-undo).
    pub undo: aai_undo::Undo,
    /// What needs the owner's attention (aai-digest).
    pub digest: aai_digest::DigestReader,
    /// Company setup export and import (aai-bundle).
    pub bundle: aai_bundle::BundleServices,
    /// Project detection, check plans, prerequisites and installs (aai-projectkit).
    pub project_setup: project_setup::ProjectSetup,
    /// Claude Code, Codex CLI, Git and the project tools, installed or updated
    /// on the owner's click (aai-projectkit).
    pub helper_apps: helper_apps::HelperService,
    /// The microphone, and speech to text on this computer (aai-voice).
    pub voice: aai_voice::VoiceService,
    /// External agent CLIs: specs, approvals, the runner and sign-in windows (aai-extagent).
    pub ext_agents: ext_agents::ExtAgents,
    /// Approved repository actions that are running now (see `repo_actions`).
    repo_action_runs: repo_actions::LiveRuns,
    /// Test commands employees are running now (see `test_runs`).
    live_tests: test_runs::LiveTests,
    /// Repository sync, CI watch and their approval queue (see `repos`).
    pub repos: repos::RepoServices,
    /// Links to the owner's other computers (see `bridge`). Off by default.
    bridge: Arc<bridge::Bridge>,
}

/// The operating system's credential store, under this application's name.
///
/// The service name stays "AmericanAI" after the rename to RivoBot: it is where the keys saved
/// by every earlier version are filed, and the credential store cannot list them to move them.
#[cfg(not(feature = "test-profile"))]
pub fn credential_store() -> Arc<dyn SecretStore> {
    Arc::new(aai_gateway::KeyringStore::new("AmericanAI")) // rebrand:keep: stored keys
}

/// Secrets of a test profile: in memory, one store for the whole process, gone
/// when it ends. The operating system's store is not reachable in this build.
#[cfg(feature = "test-profile")]
pub fn credential_store() -> Arc<dyn SecretStore> {
    static STORE: std::sync::LazyLock<Arc<MemorySecretStore>> =
        std::sync::LazyLock::new(Default::default);
    STORE.clone()
}

/// What [`AppCore::assemble_with`] can be given. The default is the real thing.
pub struct AssembleOptions {
    /// The clock automations are scheduled by.
    pub automation_clock: Arc<dyn aai_automation::Clock>,
    /// How web pages are read, with the protection against private addresses.
    pub browser: BrowserConfig,
}

impl Default for AssembleOptions {
    fn default() -> Self {
        Self {
            automation_clock: Arc::new(aai_automation::SystemClock),
            browser: BrowserConfig::default(),
        }
    }
}

impl AppCore {
    /// Open the application against a data directory, using the OS credential store.
    ///
    /// Before the database is opened, a restore staged in an earlier session
    /// is applied and, if this build will migrate the database, a copy of it
    /// is kept (see [`backups::startup`]). An error here means the database
    /// was deliberately not opened; its message says why.
    pub async fn open(data_dir: &Path) -> CoreResult<Self> {
        Self::open_with_secrets(data_dir, credential_store()).await
    }

    /// [`AppCore::open`] with a given credential store (tests use an in-memory one).
    pub async fn open_with_secrets(
        data_dir: &Path,
        secrets: Arc<dyn SecretStore>,
    ) -> CoreResult<Self> {
        let layout = backups::data_layout(data_dir);
        let marker_key = backups::marker::marker_key(secrets.as_ref())?;
        let expected = backups::marker::expected_restore(secrets.as_ref())?;
        let mut startup = backups::startup::prepare_data_folder(
            &layout.db_path,
            &data_dir.join(backups::BACKUPS_DIR_NAME),
            &marker_key,
            expected.as_deref(),
        )
        .await?;
        // Applied, undone or dropped: the marker is gone, and a copy of it
        // must not be accepted later.
        if expected.is_some()
            && !aai_backup::pending_marker_path(&layout.db_path).exists()
            && let Err(e) = backups::marker::clear_expected_restore(secrets.as_ref())
        {
            tracing::error!(error = %e, "the finished restore could not be forgotten");
            startup.notices.push(e.to_string());
        }
        let restored = startup.restore_applied;
        let db = Db::open(&layout.db_path).await?;
        let mut core =
            Self::assemble(db, secrets, data_dir.join(backups::WORKSPACES_DIR_NAME)).await?;
        core.backups = Some(Arc::new(
            backups::Backups::open(core.db.clone(), data_dir, startup, marker_key).await?,
        ));
        core.spawn_storage_sampler();
        core.spawn_attachment_cleaner();
        core.sweep_attachments(restored || aai_backup::holds_replaced_data(data_dir))
            .await;
        Ok(core)
    }

    /// Fully in-memory instance for tests: no database file, no OS credential
    /// store. Company workspaces (only created when an employee uses a tool)
    /// go under a unique folder in the system temp directory.
    pub async fn open_in_memory() -> CoreResult<Self> {
        let workspaces =
            std::env::temp_dir().join(format!("americanai-workspaces-{}", uuid::Uuid::now_v7()));
        Self::open_in_memory_at(&workspaces).await
    }

    /// In-memory instance with company workspaces under `workspaces`.
    pub async fn open_in_memory_at(workspaces: &Path) -> CoreResult<Self> {
        let db = Db::open_in_memory().await?;
        Self::assemble(
            db,
            Arc::new(MemorySecretStore::default()),
            workspaces.to_path_buf(),
        )
        .await
    }

    /// Assemble the application over an already open database. A second
    /// instance over the same database behaves like a restart of the first.
    pub async fn assemble(
        db: Db,
        secrets: Arc<dyn SecretStore>,
        workspaces: PathBuf,
    ) -> CoreResult<Self> {
        Self::assemble_with(db, secrets, workspaces, AssembleOptions::default()).await
    }

    /// [`Self::assemble`] with the parts a test has to control.
    pub async fn assemble_with(
        db: Db,
        secrets: Arc<dyn SecretStore>,
        workspaces: PathBuf,
        options: AssembleOptions,
    ) -> CoreResult<Self> {
        // Everything below reads and writes credentials through it, so it can
        // recognise them in what employees send out.
        let vault = Arc::new(secret_vault::SecretVault::new(secrets, db.pool().clone()));
        let secrets: Arc<dyn SecretStore> = vault.clone();
        let bus = EventBus::default();
        let installation = installation_id(&db).await?;
        let security = SecurityService::new(
            db.clone(),
            bus.clone(),
            adapters::security_keys(secrets.clone(), &installation),
        );
        let gateway = Gateway::new(&db, secrets.clone(), bus.clone());
        let stopped = db
            .settings()
            .get::<bool>(emergency_stop::SETTING_EMERGENCY_STOP)
            .await?
            .unwrap_or(false);
        let emergency_stop = Arc::new(AtomicBool::new(stopped));
        let cancellation = aai_workforce::RunCancellation::new();
        if stopped {
            cancellation.stop_all();
        }

        let org = OrgService::new(db.clone(), bus.clone());
        let tasks = TaskService::new(db.clone(), bus.clone());
        // Requests outside a run (plans, the assistant) end with the stop too.
        let stop = cancellation.clone();
        let router =
            Router::new(&db, gateway.clone(), bus.clone()).with_stop(Arc::new(move || {
                Box::pin(stop.app_token().cancelled_owned())
            }));

        // The data folder and the undo store come first: run tools snapshot
        // every file before they write it (see `undo_hooks`), and the
        // gatekeeper snapshots what an approved destructive call will touch.
        // The undo store resolves the workspaces folder, so it must exist.
        std::fs::create_dir_all(&workspaces).map_err(|e| {
            CoreError::Internal(format!("could not create the workspaces folder: {e}"))
        })?;
        let data_dir = workspaces
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(std::env::temp_dir);
        // Beside the workspaces in a real data folder. An in-memory instance's
        // parent is a shared temp folder, so there it stays inside its own.
        let (attachments_dir, voice_dir) =
            if workspaces.file_name() == Some(std::ffi::OsStr::new(backups::WORKSPACES_DIR_NAME)) {
                (
                    data_dir.join(attachments::ATTACHMENTS_DIR_NAME),
                    data_dir.join("voice"),
                )
            } else {
                (workspaces.join(".attachments"), workspaces.join(".voice"))
            };
        // The folders of further agent-app accounts, by the same rule. They
        // hold the vendor's own login, so no backup contains them.
        let agent_accounts_dir = if attachments_dir.parent() == Some(data_dir.as_path()) {
            data_dir.join(backups::AGENT_ACCOUNTS_DIR_NAME)
        } else {
            workspaces.join(".agent-accounts")
        };
        let attachments = attachments::AttachmentStore::new(db.pool().clone(), attachments_dir);
        let undo = aai_undo::Undo::new(
            &db,
            aai_undo::UndoConfig::new(data_dir.join("undo"), vec![workspaces.clone()]),
        )
        .map_err(|e| CoreError::Internal(format!("the undo store could not be opened: {e}")))?;
        let test_run_store = aai_projectkit::testruns::TestRunStore::new(&db);
        let live_tests = test_runs::LiveTests::default();
        // One Git for the whole app: an update of Git in the app is seen everywhere.
        let git_cli = GitCli::new();
        // A folder of the owner's that one company works in (`bridge::work`).
        let folders = bridge::company_folders(&db, &workspaces, &undo).await?;
        let mut registry = ToolRegistry::new(db.pool().clone())
            .with_events(bus.clone())
            .with_vault(vault.clone())
            // What an employee's test command really ended with.
            .with_call_watch(Arc::new(test_runs::watch::TestWatch::new(
                test_run_store.clone(),
                aai_git::WorktreeManager::new(
                    db.pool().clone(),
                    git_cli.clone(),
                    workspaces.clone(),
                ),
                live_tests.clone(),
            )))
            .with_undo_snapshots(Arc::new(undo_snapshots::UndoSnapshots::new(
                undo.clone(),
                aai_runtime::RunStore::new(&db),
            )));
        // Employees get the file and shell builtins plus web, memory, task,
        // messaging and git tools. Each call is still gated by the employee's
        // permissions and the company's approval policy.
        let comms = CommsService::builder(
            db.clone(),
            bus.clone(),
            Arc::new(adapters::OrgDirectory::new(org.clone())),
        )
        .build();
        let git_tokens: Arc<dyn aai_git::TokenStore> =
            Arc::new(adapters::SecretTokenStore(secrets.clone()));
        let git_providers = Arc::new(DefaultProviderFactory::new(git_tokens.clone())?);
        let git_service = GitService::new(&db, git_tokens.clone(), git_providers, git_cli.clone())
            .with_stored_credentials(vault.clone());
        // Kept on AppCore for repository sync, CI watching and connecting
        // repositories (GitService is Clone and shares its state).
        let git = git_service.clone();
        git.set_work_branches(Arc::new(aai_reposync::SettingsReader::new(&db)));
        let guard_extras = aai_tools::GuardExtras::default();
        guard_extras.set(guard_settings::stored_patterns(&db).await);
        let mut toolkit = ToolkitServices::new(db.clone());
        toolkit.browser = Some(BrowserService::new(
            db.clone(),
            bus.clone(),
            options.browser,
        )?);
        // One memory service: the employees' memory tools and the lessons
        // learned from reviews read and write the same store.
        let memory = MemoryService::new(&db).with_events(bus.clone());
        let learning = LessonRecorder::new(&db, memory.clone(), tasks.clone());
        toolkit.memory = Some(memory);
        toolkit.knowledge = Some(aai_memory::knowledge::KnowledgeBase::new(&db));
        toolkit.tasks = Some(tasks.clone());
        toolkit.test_runs = Some(test_run_store);
        let automation_comms = comms.clone();
        toolkit.comms = Some(comms.clone());
        register_workforce_tools(
            &mut registry,
            WorkforceToolServices {
                builtins: BuiltinConfig {
                    guard_extras: guard_extras.clone(),
                    ..BuiltinConfig::default()
                },
                toolkit,
                // Worktrees live inside each company's workspace: the same
                // directory the run's workspace is derived from below.
                git: Some(CompanyGit::new(
                    db.clone(),
                    git_service,
                    git_cli.clone(),
                    workspaces.clone(),
                )),
            },
        )?;
        // Tools of MCP servers the owner approved for employees (read from the
        // database; no server is started here).
        let mcp = McpManager::new(
            &db,
            bus.clone(),
            Arc::new(extensions::McpSecrets(secrets.clone())),
            extensions::mcp_config(&db).await?,
        )
        .with_token_store(secrets.clone())
        // GitHub's tools on the connected account stay in the caller's repositories.
        .with_call_gate(Arc::new(extensions::apps::GithubGate {
            db: db.clone(),
            git: git.clone(),
        }))?;
        let mcp_tools = McpToolset::new(mcp.clone());
        let mcp_registration = mcp_tools.register(&mut registry).await?;
        extensions::log_registration(&mcp_registration);
        let skills =
            SkillService::new(db.clone(), bus.clone(), extensions::skills_dir(&workspaces))?;
        skills.install_builtin_skills().await?;
        // Read-only reverse-engineering tools (`re.*`, permission `re.analyze`),
        // confined to the company workspaces and to the files the owner
        // authorised for the run's task; the research notebook and the code
        // index (see `jobs::register_job_tools`).
        jobs::register_job_tools(&mut registry, &db, &workspaces)?;
        // Bosses set up their hires' models through the staffing rules.
        let staffing = aai_staffing::StaffingService::new(&db);
        staffing::register_boss_tools(&mut registry, &db, &gateway, &staffing)?;
        // Plan-first: `plan.submit` for employees, and the gate in front of
        // their tools (below).
        let plan_first = aai_workforce::PlanFirst::new(db.pool().clone());
        plan_first.register(&mut registry)?;
        // `owner.ask`: employees' questions to the owner (see `questions`).
        let questions = aai_workforce::QuestionStore::new(db.pool().clone());
        registry.register(aai_workforce::AskOwnerTool::new(questions.clone()))?;
        // Permission requests of Agent Client Protocol agents are held calls
        // of this tool (see `ext_agents::permission`).
        let ext_waiting = ext_agents::Waiting::default();
        registry.register(ext_agents::PermissionTool::new(ext_waiting.clone()))?;
        let tools = Arc::new(registry);
        let pauses = aai_workforce::PauseBoard::new();
        // The tool layer and the run loop share the emergency-stop flag with chat.
        // Standing and per-run approvals are asked before a call is held, and the
        // hard-refused list applies to every call (grants/WIRING.md). The data
        // folder is the parent of `workspaces` only in a real data folder
        // (`<data>/workspaces`, see `open_with_secrets`). For an in-memory
        // instance the parent is just a temp folder: naming it would make every
        // workspace write look like touching app data. The built-in markers
        // (default folder and database names) are protected either way.
        let mut grant_policy = aai_security::GrantPolicy::new(security.clone());
        if workspaces.file_name() == Some(std::ffi::OsStr::new(backups::WORKSPACES_DIR_NAME))
            && let Some(data) = workspaces.parent()
        {
            grant_policy = grant_policy.with_app_data_dir(data.to_string_lossy().into_owned());
        }
        let notifications = NotificationService::new(db.clone(), bus.clone());
        let project_setup = project_setup::ProjectSetup::new(
            &db,
            org.clone(),
            tasks.clone(),
            notifications.clone(),
        );
        // An install the owner pre-approved runs once, as a grant, in front
        // of the grant policy (see `project_setup::gate`).
        let grant_check: Arc<dyn aai_tools::GrantCheck> = Arc::new(project_setup::install_grants(
            &project_setup,
            Arc::new(grant_check::PolicyGrants::new(grant_policy.clone())),
        ));
        // Where the owner lets pull requests be opened by themselves, the
        // engine's employees need not ask for exactly that either.
        let grant_check: Arc<dyn aai_tools::GrantCheck> =
            Arc::new(repos::publish_grants::PublishGrants {
                inner: grant_check,
                permission: repos::finish::FinishPermission::new(db.clone(), grant_policy.clone()),
                git: git.clone(),
                runs: aai_runtime::RunStore::new(&db),
                worktrees: aai_git::WorktreeManager::new(
                    db.pool().clone(),
                    git.cli().clone(),
                    &workspaces,
                ),
            });
        // What the owner put under "ask me first" in a job is held before any
        // grant is asked; it can only add a question (see `outcomes`).
        let grant_check: Arc<dyn aai_tools::GrantCheck> = Arc::new(outcomes::JobGrants {
            inner: grant_check,
            store: outcomes::OutcomeStore::new(db.pool().clone()),
        });
        // Kept in the database (and audited) so a run waiting for a person's
        // approval keeps its limit across a restart; loaded before any run
        // can continue, narrowed to the grants in force now.
        let network_scopes = Arc::new(aai_workforce::RunNetworkScopes::persistent(
            aai_workforce::ScopeStore::new(db.pool().clone(), security.audit().clone()),
        ));
        let loaded = network_scopes.load(&skills).await?;
        if loaded != aai_workforce::LoadedScopes::default() {
            tracing::info!(
                restored = loaded.restored,
                narrowed = loaded.narrowed,
                closed = loaded.closed,
                dropped = loaded.dropped,
                "run network limits loaded"
            );
        }
        // Tools of MCP servers that are no longer open are not offered to models.
        let run_tools = Arc::new(
            RegistryTools::new(
                tools.clone(),
                org.clone(),
                workspaces.clone(),
                emergency_stop.clone(),
            )
            .with_folders(folders.clone())
            .with_cancellation(cancellation.clone())
            .with_offer_filter(Arc::new(mcp_tools.clone()))
            .with_offer_filter(Arc::new(ext_agents::HidePermissionTool))
            .with_grant_check(grant_check.clone())
            // Network calls stay inside what the run's third-party skills were granted.
            .with_network_scopes(network_scopes.clone())
            // Attendance and delegation chain of each run (see `grant_choices`).
            .with_run_context(Arc::new(grant_choices::TaskRunContext::new(tasks.clone()))),
        );
        let run_rules = run_tools.clone();
        // Tasks that need a plan first: only reading until a person approves it.
        let run_tools =
            Arc::new(plan_first.gate(run_tools, tasks.clone(), aai_runtime::RunStore::new(&db)));
        // Each activation is told the company goal its task works towards.
        let goal_preparer = Arc::new(
            aai_workforce::GoalPreparer::new(
                aai_workforce::GoalStore::new(db.pool().clone()),
                aai_runtime::RunStore::new(&db),
            )
            .wrapping(run_tools.clone()),
        );
        let work = work::WorkState::default();
        let owner_offset = background::owner_utc_offset();
        let budget = aai_budget::BudgetGate::new(db.pool().clone(), owner_offset);
        // Every model call of a run is checked against the spending caps first.
        let run_models = aai_workforce::BudgetedModels::new(
            // Each employee's model comes from the router's fallback chain.
            Arc::new(
                run_hooks::FallbackModels::new(&db, router.clone())
                    // An automation's tasks use the model the owner gave it.
                    .with_automation_models(automations::AutomationModels::new(
                        db.pool().clone(),
                        notifications.clone(),
                    )),
            ),
            budget.clone(),
            gateway.clone(),
            &db,
        )
        // A job's own spending limit, in front of the company's caps.
        .with_call_limit(Arc::new(outcomes::JobLimits {
            store: outcomes::OutcomeStore::new(db.pool().clone()),
            budget: budget.clone(),
            notifications: notifications.clone(),
        }))
        .with_events(bus.clone());
        // Outermost: how hard each employee's model thinks, if the owner chose.
        let run_models = thinking::ThinkingModels::new(
            run_models,
            thinking::ThinkingStore::new(db.pool().clone()),
        );
        let engine = Engine::new(
            &db,
            bus.clone(),
            Arc::new(run_models),
            // A held tool call leaves its run WaitingForApproval; the engine
            // reads the owner's decision through `approval_resolution`.
            // Outside it, file leases: a write to a file another task is
            // working on is held or warned, never silently made (`overlap`).
            // Outermost, a question to the owner makes its run wait for the answer.
            Arc::new(aai_workforce::QuestionTools::new(
                Arc::new(overlap_tools::LeaseTools::new(
                    Arc::new(undo_hooks::UndoTools::new(
                        run_tools.clone(),
                        undo_hooks::UndoGuard::new(undo.clone(), tools.clone()),
                        folders.clone(),
                    )),
                    undo_hooks::UndoGuard::new(undo.clone(), tools.clone()),
                    folders.clone(),
                    tools.clone(),
                    overlap_tools::LeaseContext {
                        db: db.clone(),
                        org: org.clone(),
                        tasks: tasks.clone(),
                        bus: bus.clone(),
                        // Lookups only: which worktrees a task has, and their changes.
                        worktrees: Some(aai_git::WorktreeManager::new(
                            db.pool().clone(),
                            git_cli.clone(),
                            workspaces.clone(),
                        )),
                    },
                )),
                questions,
            )),
            // Owner pauses park a run after its current step (see `safety::pauses`).
            pauses.control_after(work.control(emergency_stop.clone(), cancellation.clone())),
            EngineConfig::default(),
        )
        .with_shaper(Arc::new(context_shaping::ContextShaper::new(
            context_shaping::load_policy(&db).await?,
        )));
        let staff = OrgStaff::new(org.clone());
        // Runs carry their employee in the model policy (see `run_hooks`).
        let directory = Arc::new(
            run_hooks::ContextDirectory::new(Arc::new(staff.clone())).with_tasks(tasks.clone()),
        );
        // Employees staffed on an external agent CLI work through it instead
        // of the engine (bound to the core once it is built, below).
        let ext_work = Arc::new(ext_agents::ExtWork::default());
        // Employees without tools cannot search the Knowledge Base: they are
        // given the passages that fit.
        let known = Arc::new(knowledge::handover::KnowledgePreparer::new(
            org.clone(),
            comms.clone(),
            &db,
            goal_preparer,
        ));
        // A reply in the chat also gets the conversation it belongs to.
        let chat_context =
            team_chat::ChatPreparer::new(comms.clone(), &db, engine.store().clone(), known);
        // And everyone hears of news in their company's channels.
        let chat_context = team_chat::NewsPreparer::new(
            comms.clone(),
            org.clone(),
            engine.store().clone(),
            Arc::new(chat_context),
        );
        let dispatcher = Dispatcher::new(tasks.clone(), engine.clone(), directory)
            .with_external(ext_work.clone())
            // Each activation gets the employee's granted skills, its current
            // lessons, then its tool grants, and, when its task has a worktree,
            // the repository's AGENTS.md and similar files as fenced notes, and
            // first of all its company's handbook (the owner's standing
            // instructions, which grant nothing); when
            // a run ends, its run report is attached to the task and the final
            // state of the files it snapshotted is recorded.
            .with_preparer(Arc::new(undo_hooks::UndoFinish::new(
                Arc::new(run_report_hooks::RunReportHooks::new(
                    Arc::new(
                        aai_workforce::HandbookPreparer::new(
                            aai_workforce::HandbookStore::new(db.pool().clone()),
                            engine.store().clone(),
                        )
                        .wrapping(Arc::new(
                            ProjectNotesPreparer::new(
                                // Lookups only: the registry of worktrees, by task.
                                Arc::new(TaskWorktrees::new(aai_git::WorktreeManager::new(
                                    db.pool().clone(),
                                    git_cli,
                                    workspaces.clone(),
                                ))),
                                engine.store().clone(),
                                ProjectNotesStore::new(db.pool().clone()),
                            )
                            .wrapping(Arc::new(
                                SkillPreparer::new(
                                    skills.clone(),
                                    org.clone(),
                                    engine.store().clone(),
                                )
                                .with_registry(tools.clone())
                                .with_network_scopes(network_scopes.clone())
                                // So are employees hired from a package's agent.
                                .with_employee_packages(Arc::new(jobs::market::HiredPackages::new(
                                    &db,
                                    skills.clone(),
                                )))
                                .wrapping(Arc::new(
                                    LearningPreparer::new(learning.clone(), engine.store().clone())
                                        .wrapping(Arc::new(chat_context)),
                                )),
                            )),
                        )),
                    ),
                    db.clone(),
                    tasks.clone(),
                )),
                undo.clone(),
            )));
        // Automations do real work through the same services, as the system.
        let automation_starter = automations::LateWorkStarter::default();
        let automation_checks = automations::LateChecks::default();
        let actions = WorkforceActions::new(
            tasks.clone(),
            org.clone(),
            notifications.clone(),
            emergency_stop.clone(),
        )
        .with_comms(automation_comms)
        .with_work_starter(Arc::new(automation_starter.clone()));
        // The workforce's actions plus the owner-hook actions (automation.start,
        // webhook.post); the engine is bound into the hook executor once built.
        let hook_engine = automations::LateEngine::default();
        let automation_secrets: Arc<dyn aai_automation::SecretLookup> =
            Arc::new(automations::AutomationSecrets(secrets.clone()));
        let automation_estop = actions.emergency_stop();
        let automation = AutomationService::builder(
            db.clone(),
            bus.clone(),
            Arc::new(automations::HookActions::new(
                actions,
                hook_engine.clone(),
                automation_secrets.clone(),
            )),
        )
        .catalog(automations::hook_catalog())
        .emergency_stop(automation_estop)
        .cost_estimate(Arc::new(automations::RunCostFromHistory(
            aai_analytics::AnalyticsService::new(db.clone()),
        )))
        .config(aai_automation::EngineConfig {
            // Companies' own policies are applied by the executor on top.
            approval_policy: aai_core::ApprovalPolicy::AskForHighRisk,
            pre_check_timeout: automations::CHECK_TIMEOUT,
            ..Default::default()
        })
        .secrets(automation_secrets)
        .probe(Arc::new(automation_checks.clone()))
        .clock(options.automation_clock)
        .build();
        hook_engine.bind(automation.clone());
        let planner = PlannerService::new(db.clone(), bus.clone(), PlannerConfig::default())
            .with_company_view(Arc::new(planner_adapters::OrgCompanyView {
                org: org.clone(),
                tasks: tasks.clone(),
            }))
            .with_sink(Arc::new(planner_adapters::TaskPlanSink {
                db: db.clone(),
                tasks: tasks.acting_as(Actor::Owner),
                notifications: notifications.clone(),
            }));
        let assistant_owner = Arc::new(std::sync::RwLock::new(None));
        // Set once the agent apps exist, below.
        let boss_cli: Arc<std::sync::OnceLock<boss_planner::BossCli>> = Arc::default();
        let assistant = aai_assistant::Assistant::builder(
            db.clone(),
            bus.clone(),
            router.clone(),
            tasks.clone(),
            org.clone(),
        )
        .planning(Arc::new(planner_adapters::AssistantPlanningDesk {
            planner: planner.clone(),
            org: org.clone(),
            router: router.clone(),
            emergency_stop: emergency_stop.clone(),
            owner: assistant_owner.clone(),
            boss_cli: boss_cli.clone(),
        }))
        .build();

        // Integration services (INTEGRATION_PLAN.md §2). Each is built over the
        // same database; none starts work by itself.
        let catalog = aai_models::CatalogStore::new(db.pool().clone());
        let jobs = aai_jobs::JobLibrary::new(&db);
        // The same policy the gatekeeper asks, so grants the owner makes from
        // the Reviews card protect the same data folder.
        let grants = grant_policy;
        let digest = aai_digest::DigestReader::new(&db);
        let bundle = aai_bundle::BundleServices::new(org.clone())
            .with_skills(skills.clone())
            .with_automation(automation.clone())
            .with_mcp(mcp.clone())
            .with_knowledge(knowledge::KnowledgeBase::new(&db))
            // So an imported employee keeps the limit of the package they came from.
            .with_origins(Arc::new(jobs::market::HiredPackages::new(
                &db,
                skills.clone(),
            )));
        let ext_agents = ext_agents::ExtAgents::new(
            &db,
            org.clone(),
            budget.clone(),
            emergency_stop.clone(),
            secrets.clone(),
            ext_waiting,
            agent_accounts_dir,
        );

        let repos = repos::RepoServices::new(repos::RepoParts {
            db: &db,
            git: git.clone(),
            tokens: git_tokens.clone(),
            tasks: tasks.clone(),
            org: org.clone(),
            runs: engine.store().clone(),
            notifications: notifications.clone(),
            emergency_stop: emergency_stop.clone(),
        });

        let core = Self {
            vault,
            db,
            bus,
            gateway,
            org,
            tasks,
            router,
            engine,
            dispatcher,
            tools,
            notifications,
            comms,
            chat: Default::default(),
            security,
            planner,
            integrity: Arc::default(),
            staff,
            folders,
            emergency_stop,
            stop: Arc::default(),
            cancellation,
            grant_check,
            run_rules,
            network_scopes,
            turns: chat::TurnRegistry::default(),
            work,
            pauses,
            backups: None,
            learning,
            automation,
            mcp,
            mcp_tools,
            mcp_registration: Arc::new(mcp_registration),
            skills,
            assistant,
            assistant_owner,
            guard_extras,
            secrets,
            git,
            git_tokens,
            data_dir,
            attachments,
            owner_offset,
            catalog,
            staffing,
            jobs,
            budget,
            grants,
            plan_first,
            undo,
            digest,
            bundle,
            project_setup,
            helper_apps: helper_apps::HelperService::new(Arc::new(helper_apps::ThisComputer)),
            voice: aai_voice::VoiceService::new(voice_dir),
            ext_agents,
            repo_action_runs: repo_actions::LiveRuns::default(),
            live_tests,
            repos,
            bridge: Arc::default(),
        };
        // The assistant's planning desk plans with the same parts.
        let _ = boss_cli.set(core.boss_cli());
        automation_starter.bind(core.clone());
        automation_checks.bind(core.clone());
        ext_work.bind(core.clone());
        core.spawn_event_persister();
        core.spawn_mcp_gate_refresh();
        core.spawn_message_events();
        core.spawn_review_throttle_follower();
        core.follow_bridge_resume();
        // Security-relevant events go to the tamper-evident audit trail.
        core.security.spawn_event_recorder();
        // Delegated work is followed for the life of the process; reports
        // appear in the assistant's conversation as the work moves.
        core.assistant.spawn_follower();
        tokio::spawn(core.notifications.clone().forward_bus_events());
        // Skills that left the app stay with who uses them. A failure leaves
        // everything as it was and is tried again at the next start.
        match core.keep_moved_skills().await {
            Ok(moved) if !moved.is_empty() => {
                tracing::info!(?moved, "built-in skills that moved to the marketplace");
            }
            Ok(_) => {}
            Err(e) => {
                tracing::error!(error = %e, "could not carry over skills that moved to the marketplace");
            }
        }
        // Before any work resumes: employees ask as the job they were hired for says.
        match core.keep_job_rules().await {
            Ok(kept) if kept != Default::default() => {
                tracing::info!(?kept, "approval rules of jobs that count again");
            }
            Ok(_) => {}
            Err(e) => {
                tracing::error!(error = %e, "could not give employees the approval rule of their job");
            }
        }
        Ok(core)
    }

    /// The task engine acting as the owner: changes are attributed to the
    /// human in the status history and in event payloads.
    pub fn owner_tasks(&self) -> TaskService {
        self.tasks.acting_as(Actor::Owner)
    }

    /// The emergency-stop flag itself, for building a tool context outside a run.
    pub fn emergency_stop_flag(&self) -> Arc<AtomicBool> {
        self.emergency_stop.clone()
    }

    /// Where company workspaces live.
    pub fn workspaces_dir(&self) -> &Path {
        self.folders.workspaces()
    }

    /// Single writer of the durable event log: everything published on the bus is persisted.
    fn spawn_event_persister(&self) {
        let mut rx = self.bus.subscribe();
        let log = self.db.events();
        tokio::spawn(async move {
            loop {
                match rx.recv().await {
                    Ok(ev) => {
                        if let Err(e) = log.append(&ev).await {
                            tracing::error!(error = %e, "failed to persist event");
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(n)) => {
                        tracing::error!(
                            missed = n,
                            "event persister lagged; events were not recorded"
                        );
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                }
            }
        });
    }

    // ---- conversations ---------------------------------------------------

    pub fn conversations(&self) -> ConversationStore {
        ConversationStore::new(self.db.pool().clone())
    }

    /// A conversation with all of its messages.
    pub async fn conversation_thread(&self, id: ConversationId) -> CoreResult<ConversationThread> {
        let store = self.conversations();
        let conversation = store
            .get(id)
            .await?
            .ok_or_else(|| CoreError::not_found("conversation", id))?;
        Ok(ConversationThread {
            conversation,
            messages: store.messages(id).await?,
        })
    }

    pub async fn rename_conversation(
        &self,
        id: ConversationId,
        title: &str,
    ) -> CoreResult<Conversation> {
        let title = title.trim();
        if title.is_empty() {
            return Err(CoreError::Invalid("a title is required".into()));
        }
        let store = self.conversations();
        if !store.rename(id, title).await? {
            return Err(CoreError::not_found("conversation", id));
        }
        store
            .get(id)
            .await?
            .ok_or_else(|| CoreError::not_found("conversation", id))
    }

    /// Choose the account and model the conversation will use from its next turn on.
    pub async fn set_conversation_model(
        &self,
        id: ConversationId,
        account: aai_core::id::AccountId,
        model_id: &str,
    ) -> CoreResult<Conversation> {
        let model_id = model_id.trim();
        if model_id.is_empty() {
            return Err(CoreError::Invalid("a model must be chosen".into()));
        }
        self.gateway.account(account).await?;
        let store = self.conversations();
        if !store.set_model(id, account, model_id).await? {
            return Err(CoreError::not_found("conversation", id));
        }
        store
            .get(id)
            .await?
            .ok_or_else(|| CoreError::not_found("conversation", id))
    }

    pub async fn delete_conversation(&self, id: ConversationId) -> CoreResult<()> {
        let files = self.files_of(id).await?;
        if !self.conversations().delete(id).await? {
            return Err(CoreError::not_found("conversation", id));
        }
        self.delete_attachment_files(files).await;
        Ok(())
    }

    /// Guard for anything that would start model or tool activity.
    pub fn ensure_running(&self) -> CoreResult<()> {
        if self.is_stopped() {
            return Err(stop_refusal("emergency stop is engaged"));
        }
        Ok(())
    }
}

/// Refused because the emergency stop is on.
pub(crate) fn stop_refusal(message: &str) -> CoreError {
    Refusal::new(RefusalCode::EmergencyStop, message).into()
}

#[cfg(test)]
mod unattended_reads_tests;

#[cfg(test)]
mod tests {
    use super::*;

    /// Checked without the operating system's store: its type is not even
    /// imported in this build.
    #[cfg(feature = "test-profile")]
    #[test]
    fn a_test_profile_keeps_secrets_in_one_store_in_memory() {
        credential_store().set("test.profile", "made-up").unwrap();
        // The recovery window asks for the store again and must see the same.
        let again = credential_store();
        assert_eq!(
            again.get("test.profile").unwrap().as_deref(),
            Some("made-up")
        );
        again.delete("test.profile").unwrap();
    }

    #[tokio::test]
    async fn emergency_stop_persists_and_is_logged() {
        let core = AppCore::open_in_memory().await.unwrap();
        assert!(core.ensure_running().is_ok());
        core.set_emergency_stop(true).await.unwrap();
        assert!(core.ensure_running().is_err());
        assert_eq!(
            core.db
                .settings()
                .get::<bool>("emergency_stop")
                .await
                .unwrap(),
            Some(true)
        );
        // The persister runs on a background task.
        for _ in 0..50 {
            if !core.db.events().recent(5).await.unwrap().is_empty() {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        panic!("emergency stop event was not persisted");
    }

    #[tokio::test]
    async fn emergency_stop_cancels_running_tool_calls_until_released() {
        let core = AppCore::open_in_memory().await.unwrap();
        let run = aai_core::id::RunId::new();
        let running = core.cancellation.begin_run(run);
        let approved_call = core.cancellation.app_token();
        core.set_emergency_stop(true).await.unwrap();
        assert!(running.is_cancelled() && approved_call.is_cancelled());
        // Anything started while engaged is cancelled from the outset.
        assert!(core.cancellation.begin_run(run).is_cancelled());
        core.set_emergency_stop(false).await.unwrap();
        assert!(!core.cancellation.app_token().is_cancelled());
        assert!(!core.cancellation.begin_run(run).is_cancelled());
    }
}
