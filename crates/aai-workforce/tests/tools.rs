//! Agents using real tools through the registry, under stored permissions.

use aai_core::EventBus;
use aai_gateway::*;
use aai_org::{NewCompany, NewEmployee, OrgService, RoleKind};
use aai_router::Router;
use aai_runtime::{Engine, EngineConfig, Run};
use aai_storage::Db;
use aai_tasks::{NewTask, TaskService, TaskStatus};
use aai_tools::{ApprovalStatus, BuiltinConfig, ToolRegistry, register_builtins};
use aai_workforce::*;
use serde_json::json;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

struct World {
    tasks: TaskService,
    org: OrgService,
    dispatcher: Dispatcher,
    registry: Arc<ToolRegistry>,
    mock: MockProvider,
    company: aai_core::id::CompanyId,
    dir: tempfile::TempDir,
}

async fn world() -> World {
    let db = Db::open_in_memory().await.unwrap();
    let bus = EventBus::new(4096);
    let gw = Gateway::new(&db, Arc::new(MemorySecretStore::default()), bus.clone());
    let router = Router::new(&db, gw.clone(), bus.clone());
    let org = OrgService::new(db.clone(), bus.clone());
    let tasks = TaskService::new(db.clone(), bus.clone());
    let dir = tempfile::tempdir().unwrap();

    let mut registry = ToolRegistry::new(db.pool().clone()).with_events(bus.clone());
    register_builtins(&mut registry, BuiltinConfig::default()).unwrap();
    let registry = Arc::new(registry);
    let tools = Arc::new(RegistryTools::new(registry.clone(), org.clone(), dir.path(), Arc::new(AtomicBool::new(false))));

    let engine = Engine::new(&db, bus.clone(), Arc::new(RoutedModels::new(&db, router)), tools.clone(), Arc::new(|_: &Run| None::<String>), EngineConfig::default());
    let dispatcher = Dispatcher::new(tasks.clone(), engine, Arc::new(OrgStaff::new(org.clone()))).with_preparer(tools);

    let mock = MockProvider::new(&["m"]);
    let acc = gw.add_account(NewAccount { provider: ProviderKind::Mock, display_name: "Main".into(), base_url: None, api_key: None, account_group: None, priority: Some(1), monthly_limit_usd: None }).await.unwrap();
    gw.install_provider(acc.id, Arc::new(mock.clone()));
    gw.discover_models(acc.id).await.unwrap();

    let company = org.create_company(NewCompany::named("Studio")).await.unwrap().id;
    World { tasks, org, dispatcher, registry, mock, company, dir }
}

impl World {
    async fn employee(&self, tools: &[&str]) -> aai_core::id::EmployeeId {
        let mut e = NewEmployee::new(self.company, "Ada", "Developer", RoleKind::Specialist);
        e.profile.tool_permissions = tools.iter().map(|t| t.to_string()).collect();
        self.org.hire_employee(e).await.unwrap().id
    }
    async fn task_for(&self, who: aai_core::id::EmployeeId) -> aai_core::id::TaskId {
        let mut new = NewTask::new(self.company, "Write the notes file");
        new.status = Some(TaskStatus::Ready);
        let t = self.tasks.create_task(new).await.unwrap();
        self.tasks.assign(t.id, who).await.unwrap();
        t.id
    }
    fn workspace(&self) -> std::path::PathBuf {
        self.dir.path().join(self.company.to_string())
    }
}

fn call(name: &str, args: serde_json::Value) -> MockStep {
    MockStep::Respond(ChatResponse {
        model: "m".into(),
        message: Message { role: Role::Assistant, content: vec![ContentPart::ToolCall { id: format!("c-{name}"), name: name.into(), arguments: args }] },
        stop_reason: StopReason::ToolUse,
        usage: Usage { input_tokens: Some(1), output_tokens: Some(1) },
    })
}

fn tool_result_text(req: &ChatRequest) -> String {
    req.messages.iter().flat_map(|m| m.content.iter()).filter_map(|p| match p { ContentPart::ToolResult { content, .. } => Some(format!("{content:?}")), _ => None }).collect()
}

#[tokio::test]
async fn an_employee_with_write_permission_writes_a_real_file_in_the_company_workspace() {
    let w = world().await;
    let ada = w.employee(&["fs.read", "fs.write"]).await;
    w.mock.push(call("fs_write", json!({"path": "notes/plan.md", "content": "# Plan\n"}))).push(MockStep::Text("Written.".into()));
    let out = w.dispatcher.work_on(w.task_for(ada).await).await.unwrap();

    assert_eq!(out.task.status, TaskStatus::Completed);
    assert_eq!(std::fs::read_to_string(w.workspace().join("notes/plan.md")).unwrap(), "# Plan\n");
    // The model was offered only what the employee may use.
    let offered: Vec<String> = w.mock.requests()[0].tools.iter().map(|t| t.name.clone()).collect();
    assert!(offered.contains(&"fs_write".to_string()) && offered.contains(&"fs_read".to_string()));
    assert!(!offered.iter().any(|n| n == "shell_run" || n == "http_fetch"), "{offered:?}");
    // And the call is in the audit trail against the run.
    let audit = w.registry.audit().for_run(out.run.id).await.unwrap();
    assert_eq!(audit.len(), 1);
    assert_eq!(audit[0].tool, "fs.write");
}

#[tokio::test]
async fn a_tool_the_employee_lacks_is_refused_even_if_the_model_asks_for_it() {
    let w = world().await;
    let ada = w.employee(&["fs.read"]).await;
    w.mock
        .push(call("fs_write", json!({"path": "x.txt", "content": "nope"})))
        .push(call("fs_read", json!({"path": "../outside.txt"})))
        .push(MockStep::Text("Could not write.".into()));
    std::fs::write(w.dir.path().join("outside.txt"), "secret").unwrap();
    w.dispatcher.work_on(w.task_for(ada).await).await.unwrap();

    assert!(!w.workspace().join("x.txt").exists());
    let reqs = w.mock.requests();
    assert!(tool_result_text(&reqs[1]).contains("permission_denied"));
    // Reading outside the company workspace is rejected by the sandbox.
    let last = tool_result_text(&reqs[2]);
    assert!(last.contains("path_rejected") && !last.contains("secret"), "{last}");
}

#[tokio::test]
async fn a_high_risk_action_is_held_for_approval_and_does_not_run() {
    let w = world().await;
    let ada = w.employee(&["fs.read", "fs.write"]).await;
    std::fs::create_dir_all(w.workspace()).unwrap();
    std::fs::write(w.workspace().join("keep.txt"), "important").unwrap();
    w.mock.push(call("fs_delete", json!({"path": "keep.txt"}))).push(MockStep::Text("Waiting for approval.".into()));
    let out = w.dispatcher.work_on(w.task_for(ada).await).await.unwrap();

    assert!(w.workspace().join("keep.txt").exists(), "the file must still be there");
    assert!(tool_result_text(&w.mock.requests()[1]).contains("needs approval from a person"));
    let pending = w.registry.approvals().list_pending(Some(w.company)).await.unwrap();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].status, ApprovalStatus::Pending);
    assert_eq!(pending[0].tool, "fs.delete");
    assert_eq!(pending[0].run_id, out.run.id);
}

#[tokio::test]
async fn role_grants_never_yield_elevated_permissions() {
    let all: Vec<String> = aai_org::tools::STANDARD.iter().map(|s| s.to_string()).collect();
    let p = permissions_for(&all);
    for elevated in ["fs.sensitive", "shell.unrestricted", "http.local"] {
        assert!(!p.has(elevated), "{elevated}");
    }
    assert!(p.has("fs.read") && p.has("shell.run") && p.has("build.cargo") && p.has("http.fetch"));
    // Unknown grants carry nothing beyond the baseline every employee with tools holds.
    let unknown = permissions_for(&["*".into(), "fs.*".into(), "unknown".into()]);
    let mut got: Vec<&str> = unknown.iter().collect();
    got.sort();
    let mut expected = BASELINE_PERMISSIONS.to_vec();
    expected.sort();
    assert_eq!(got, expected);
    // No grant at all (for example a suspended employee) means no permission at all.
    assert!(permissions_for(&[]).iter().next().is_none());
    // git includes push and PR; web.search includes fetching; web.fetch keeps http.fetch.
    let p = permissions_for(&["git".into(), "web.search".into(), "web.fetch".into(), "task.manage".into(), "message.send".into()]);
    for granted in ["git.read", "git.write", "git.push", "git.pr", "web.search", "web.fetch", "http.fetch", "task.propose", "message.send"] {
        assert!(p.has(granted), "{granted}");
    }
    assert_eq!(unbacked_tools(&["git".into(), "browser".into(), "deploy".into()]), ["browser", "deploy"]);
}
