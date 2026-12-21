//! Runs reach the grant check through `RegistryTools`: a covered call runs
//! without being held, and the run's grants end when the run ends.

use aai_core::ApprovalPolicy;
use aai_core::EventBus;
use aai_core::id::RunId;
use aai_gateway::*;
use aai_org::{CompanyPolicy, NewCompany, NewEmployee, OrgService, RoleKind};
use aai_router::Router;
use aai_runtime::{AgentStatus, Engine, EngineConfig, Run};
use aai_storage::Db;
use aai_tasks::{NewTask, TaskService, TaskStatus};
use aai_tools::{
    BuiltinConfig, GrantAnswer, GrantCall, GrantCheck, ToolRegistry, register_builtins,
};
use aai_workforce::*;
use async_trait::async_trait;
use serde_json::json;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

/// Answers with a fixed result and records what it was asked.
#[derive(Default)]
struct Recording {
    allow: bool,
    checked: Mutex<Vec<String>>,
    ended: Mutex<Vec<RunId>>,
}

#[async_trait]
impl GrantCheck for Recording {
    async fn check(&self, call: &GrantCall) -> Result<GrantAnswer, String> {
        self.checked.lock().unwrap().push(call.tool.clone());
        Ok(if self.allow {
            GrantAnswer::Allowed {
                grant_id: "g-1".into(),
            }
        } else {
            GrantAnswer::NeedsHuman {
                reason: "no grant".into(),
            }
        })
    }

    async fn look(&self, call: &GrantCall) -> Result<GrantAnswer, String> {
        self.check(call).await
    }

    fn hard_refusal(&self, _call: &GrantCall) -> Option<String> {
        None
    }

    async fn run_ended(&self, run: RunId) {
        self.ended.lock().unwrap().push(run);
    }
}

fn call(name: &str, args: serde_json::Value) -> MockStep {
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

/// An employee asked to write `notes.md` in a company whose policy holds every
/// change for approval, worked once with `grants` in front of the tool gate.
/// (Deletions would not do: a grant never covers them.)
async fn write_with(grants: Arc<Recording>) -> (aai_runtime::Run, TaskStatus, bool) {
    let db = Db::open_in_memory().await.unwrap();
    let bus = EventBus::new(4096);
    let gw = Gateway::new(&db, Arc::new(MemorySecretStore::default()), bus.clone());
    let router = Router::new(&db, gw.clone(), bus.clone());
    let org = OrgService::new(db.clone(), bus.clone());
    let tasks = TaskService::new(db.clone(), bus.clone());
    let dir = tempfile::tempdir().unwrap();

    let mut registry = ToolRegistry::new(db.pool().clone()).with_events(bus.clone());
    register_builtins(&mut registry, BuiltinConfig::default()).unwrap();
    let tools = Arc::new(
        RegistryTools::new(
            Arc::new(registry),
            org.clone(),
            dir.path(),
            Arc::new(AtomicBool::new(false)),
        )
        .with_grant_check(grants),
    );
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
        .create_company(NewCompany {
            policy: CompanyPolicy {
                approval_policy: ApprovalPolicy::AlwaysAsk,
                ..Default::default()
            },
            ..NewCompany::named("Studio")
        })
        .await
        .unwrap()
        .id;
    let mut e = NewEmployee::new(company, "Ada", "Developer", RoleKind::Specialist);
    e.profile.tool_permissions = vec!["fs.read".into(), "fs.write".into()];
    let ada = org.hire_employee(e).await.unwrap().id;

    let workspace = dir.path().join(company.to_string());
    std::fs::create_dir_all(&workspace).unwrap();
    mock.push(call(
        "fs_write",
        json!({"path": "notes.md", "content": "# Notes\n"}),
    ))
    .push(MockStep::Text("Done.".into()));

    let mut new = NewTask::new(company, "Write the notes");
    new.status = Some(TaskStatus::Ready);
    let task = tasks.create_task(new).await.unwrap();
    tasks.assign(task.id, ada).await.unwrap();
    let out = dispatcher.work_on(task.id).await.unwrap();
    (
        out.run,
        out.task.status,
        workspace.join("notes.md").exists(),
    )
}

#[tokio::test]
async fn without_a_grant_the_call_is_held_and_run_grants_stay() {
    let grants = Arc::new(Recording::default());
    let (run, _, written) = write_with(grants.clone()).await;

    assert_eq!(run.status, AgentStatus::WaitingForApproval);
    assert!(!written, "a held call does not run");
    assert_eq!(
        *grants.checked.lock().unwrap(),
        vec!["fs.write".to_string()]
    );
    // The run continues after the decision, so its grants must not end yet.
    assert!(grants.ended.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_covering_grant_runs_the_call_and_the_run_grants_end_with_the_run() {
    let grants = Arc::new(Recording {
        allow: true,
        ..Default::default()
    });
    let (run, _, written) = write_with(grants.clone()).await;

    assert_eq!(run.status, AgentStatus::Completed);
    assert!(written, "the granted call ran");
    assert_eq!(
        *grants.checked.lock().unwrap(),
        vec!["fs.write".to_string()]
    );
    assert_eq!(*grants.ended.lock().unwrap(), vec![run.id]);
}
