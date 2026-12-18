//! AmericanAI composition root.
//!
//! [`AppCore`] wires the subsystems together. The desktop app, the Bridge
//! service and integration tests all construct one of these; none of them
//! reach into subsystems' internals.

pub mod activity;
mod adapters;
pub mod analytics;
pub mod audit;
pub mod chat;
pub mod conversations;
pub mod local;
pub mod models;
mod planner_adapters;
pub mod planning;
pub mod preferences;
pub mod projects;
pub mod reviews;
pub mod views;
pub mod work;

pub use activity::{ActivityCursor, ActivityPage, ActivityQuery};
pub use analytics::{Bucket, UsagePoint};
pub use audit::AuditIntegrity;
pub use chat::{CancelReason, TurnEvent, TurnRequest};
pub use conversations::{
    Conversation, ConversationId, ConversationMessage, ConversationStore, ConversationThread,
    NewConversation, ReplyMeta, TurnError,
};
pub use local::LocalProbe;
pub use models::ModelEntry;
pub use planning::PlanApproval;
pub use preferences::{Accent, Preferences, Theme};
pub use projects::{NewProjectMilestone, ProjectRow, ProjectView};
pub use reviews::CriterionVerdict;
pub use views::{
    ApprovalView, Briefing, CompanyBrief, CompanyOverview, EmployeeProfileView, EmployeeRow,
    OrgView, RunDetail, RunSummary, TaskBrief, TaskView, WorkCounts,
};
pub use work::{
    ActiveWork, ApprovalOutcome, RecoveredRun, RecoveryReport, ResumeAttempt, WorkError,
    mock_script_from_json,
};

use aai_browser::{BrowserConfig, BrowserService};
use aai_comms::{CommsService, NotificationService};
use aai_core::{CoreError, CoreResult, Event, EventBus, EventKind};
use aai_gateway::{Gateway, KeyringStore, MemorySecretStore, SecretStore};
use aai_git::{DefaultProviderFactory, GitCli, GitService};
use aai_memory::MemoryService;
use aai_org::OrgService;
use aai_planner::{PlannerConfig, PlannerService};
use aai_router::Router;
use aai_runtime::{Engine, EngineConfig};
use aai_security::SecurityService;
use aai_storage::Db;
use aai_tasks::{Actor, TaskService};
use aai_toolkit::ToolkitServices;
use aai_tools::{BuiltinConfig, ToolRegistry};
use aai_workforce::{
    CompanyGit, Dispatcher, OrgStaff, RegistryTools, RoutedModels, WorkforceToolServices,
    register_workforce_tools,
};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

const SETTING_EMERGENCY_STOP: &str = "emergency_stop";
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
    /// Each company works in its own folder under this directory.
    workspaces: PathBuf,
    /// The one emergency-stop flag: chat turns, new task work, runs in flight
    /// and tool execution all read this same value.
    emergency_stop: Arc<AtomicBool>,
    turns: chat::TurnRegistry,
    work: work::WorkState,
}

impl AppCore {
    /// Open the application against a data directory, using the OS credential store.
    pub async fn open(data_dir: &Path) -> CoreResult<Self> {
        let db = Db::open(&data_dir.join("americanai.db")).await?;
        Self::assemble(
            db,
            Arc::new(KeyringStore::new("AmericanAI")),
            data_dir.join("workspaces"),
        )
        .await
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
            .get::<bool>(SETTING_EMERGENCY_STOP)
            .await?
            .unwrap_or(false);
        let emergency_stop = Arc::new(AtomicBool::new(stopped));

        let org = OrgService::new(db.clone(), bus.clone());
        let tasks = TaskService::new(db.clone(), bus.clone());
        let router = Router::new(&db, gateway.clone(), bus.clone());

        let mut registry = ToolRegistry::new(db.pool().clone()).with_events(bus.clone());
        // Employees get the file and shell builtins plus web, memory, task,
        // messaging and git tools. Each call is still gated by the employee's
        // permissions and the company's approval policy.
        let comms = CommsService::builder(
            db.clone(),
            bus.clone(),
            Arc::new(adapters::OrgDirectory::new(org.clone())),
        )
        .build();
        let git_cli = GitCli::new();
        let git_tokens: Arc<dyn aai_git::TokenStore> =
            Arc::new(adapters::SecretTokenStore(secrets));
        let git_providers = Arc::new(DefaultProviderFactory::new(git_tokens.clone())?);
        let git_service = GitService::new(&db, git_tokens, git_providers, git_cli.clone());
        let mut toolkit = ToolkitServices::new(db.clone());
        toolkit.browser = Some(BrowserService::new(
            db.clone(),
            bus.clone(),
            BrowserConfig::default(),
        )?);
        toolkit.memory = Some(MemoryService::new(&db).with_events(bus.clone()));
        toolkit.tasks = Some(tasks.clone());
        toolkit.comms = Some(comms);
        register_workforce_tools(
            &mut registry,
            WorkforceToolServices {
                builtins: BuiltinConfig::default(),
                toolkit,
                // Worktrees live inside each company's workspace: the same
                // directory the run's workspace is derived from below.
                git: Some(CompanyGit::new(
                    db.clone(),
                    git_service,
                    git_cli,
                    workspaces.clone(),
                )),
            },
        )?;
        let tools = Arc::new(registry);
        // The tool layer and the run loop share the emergency-stop flag with chat.
        let run_tools = Arc::new(RegistryTools::new(
            tools.clone(),
            org.clone(),
            workspaces.clone(),
            emergency_stop.clone(),
        ));
        let work = work::WorkState::default();
        let engine = Engine::new(
            &db,
            bus.clone(),
            Arc::new(RoutedModels::new(&db, router.clone())),
            // A held tool call leaves its run WaitingForApproval; the engine
            // reads the owner's decision through `approval_resolution`.
            run_tools.clone(),
            work.control(emergency_stop.clone()),
            EngineConfig::default(),
        );
        let staff = OrgStaff::new(org.clone());
        let dispatcher = Dispatcher::new(tasks.clone(), engine.clone(), Arc::new(staff.clone()))
            .with_preparer(run_tools);
        let notifications = NotificationService::new(db.clone(), bus.clone());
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

        let core = Self {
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
            security,
            planner,
            integrity: Arc::default(),
            staff,
            workspaces,
            emergency_stop,
            turns: chat::TurnRegistry::default(),
            work,
        };
        core.spawn_event_persister();
        // Security-relevant events go to the tamper-evident audit trail.
        core.security.spawn_event_recorder();
        tokio::spawn(core.notifications.clone().forward_bus_events());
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
        &self.workspaces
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

    pub fn is_stopped(&self) -> bool {
        self.emergency_stop.load(Ordering::SeqCst)
    }

    /// Engage or release the global emergency stop. Persisted, so it survives restarts.
    ///
    /// While engaged: chat turns in flight are cancelled and new ones refused;
    /// task work cannot start; employee runs in flight pause after the step
    /// they are on; and the tool gatekeeper denies every call.
    pub async fn set_emergency_stop(&self, stop: bool) -> CoreResult<()> {
        self.db
            .settings()
            .set(SETTING_EMERGENCY_STOP, &stop)
            .await?;
        self.emergency_stop.store(stop, Ordering::SeqCst);
        if stop {
            let halted = self.turns.cancel_all(CancelReason::EmergencyStop);
            if halted > 0 {
                tracing::warn!(halted, "emergency stop halted running chat turns");
            }
        }
        let (kind, msg) = if stop {
            (
                EventKind::EmergencyStop,
                "Emergency stop engaged: all agent activity halted",
            )
        } else {
            (EventKind::EmergencyResume, "Emergency stop released")
        };
        self.bus
            .publish(Event::new(kind, msg, serde_json::Value::Null));
        Ok(())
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
        if !self.conversations().delete(id).await? {
            return Err(CoreError::not_found("conversation", id));
        }
        Ok(())
    }

    /// Guard for anything that would start model or tool activity.
    pub fn ensure_running(&self) -> CoreResult<()> {
        if self.is_stopped() {
            return Err(CoreError::PermissionDenied(
                "emergency stop is engaged".into(),
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
