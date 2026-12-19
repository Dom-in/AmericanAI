//! Agents using real tools through the registry, under stored permissions.

use aai_core::EventBus;
use aai_gateway::*;
use aai_org::{NewCompany, NewEmployee, OrgService, RoleKind};
use aai_router::Router;
use aai_runtime::{AgentStatus, ApprovalResolution, Engine, EngineConfig, Run};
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
    World {
        tasks,
        org,
        dispatcher,
        registry,
        mock,
        company,
        dir,
    }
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

fn tool_result_text(req: &ChatRequest) -> String {
    req.messages
        .iter()
        .flat_map(|m| m.content.iter())
        .filter_map(|p| match p {
            ContentPart::ToolResult { content, .. } => Some(format!("{content:?}")),
            _ => None,
        })
        .collect()
}

#[tokio::test]
async fn an_employee_with_write_permission_writes_a_real_file_in_the_company_workspace() {
    let w = world().await;
    let ada = w.employee(&["fs.read", "fs.write"]).await;
    w.mock
        .push(call(
            "fs_write",
            json!({"path": "notes/plan.md", "content": "# Plan\n"}),
        ))
        .push(MockStep::Text("Written.".into()));
    let out = w.dispatcher.work_on(w.task_for(ada).await).await.unwrap();

    assert_eq!(out.task.status, TaskStatus::Completed);
    assert_eq!(
        std::fs::read_to_string(w.workspace().join("notes/plan.md")).unwrap(),
        "# Plan\n"
    );
    // The model was offered only what the employee may use.
    let offered: Vec<String> = w.mock.requests()[0]
        .tools
        .iter()
        .map(|t| t.name.clone())
        .collect();
    assert!(offered.contains(&"fs_write".to_string()) && offered.contains(&"fs_read".to_string()));
    assert!(
        !offered
            .iter()
            .any(|n| n == "shell_run" || n == "http_fetch"),
        "{offered:?}"
    );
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
        .push(call(
            "fs_write",
            json!({"path": "x.txt", "content": "nope"}),
        ))
        .push(call("fs_read", json!({"path": "../outside.txt"})))
        .push(MockStep::Text("Could not write.".into()));
    std::fs::write(w.dir.path().join("outside.txt"), "secret").unwrap();
    w.dispatcher.work_on(w.task_for(ada).await).await.unwrap();

    assert!(!w.workspace().join("x.txt").exists());
    let reqs = w.mock.requests();
    assert!(tool_result_text(&reqs[1]).contains("permission_denied"));
    // Reading outside the company workspace is rejected by the sandbox.
    let last = tool_result_text(&reqs[2]);
    assert!(
        last.contains("path_rejected") && !last.contains("secret"),
        "{last}"
    );
}

/// The tool result the model was shown for one call, in the n-th request.
fn result_for(w: &World, n: usize, call_id: &str) -> Option<(String, bool)> {
    w.mock.requests()[n]
        .messages
        .iter()
        .flat_map(|m| m.content.clone())
        .find_map(|p| match p {
            ContentPart::ToolResult {
                call_id: id,
                content,
                is_error,
            } if id == call_id => Some((content, is_error)),
            _ => None,
        })
}

impl World {
    /// An employee, a task asking to delete `keep.txt`, and its run held on that call.
    async fn held_delete(
        &self,
        after: &str,
    ) -> (
        aai_core::id::EmployeeId,
        aai_core::id::TaskId,
        aai_runtime::Run,
        aai_tools::ApprovalRequest,
    ) {
        let ada = self.employee(&["fs.read", "fs.write"]).await;
        std::fs::create_dir_all(self.workspace()).unwrap();
        std::fs::write(self.workspace().join("keep.txt"), "important").unwrap();
        self.mock
            .push(call("fs_delete", json!({"path": "keep.txt"})))
            .push(MockStep::Text(after.into()));
        let task = self.task_for(ada).await;
        let out = self.dispatcher.work_on(task).await.unwrap();
        assert_eq!(out.run.status, AgentStatus::WaitingForApproval);
        assert_eq!(out.task.status, TaskStatus::Waiting);
        assert!(
            out.task
                .status_reason
                .unwrap()
                .message
                .contains("approve `fs_delete`")
        );
        let pending = self
            .registry
            .approvals()
            .list_pending(Some(self.company))
            .await
            .unwrap();
        assert_eq!(pending.len(), 1);
        (ada, task, out.run, pending[0].clone())
    }

    /// Run an approved request exactly once, as the application does.
    async fn run_approved(
        &self,
        ada: aai_core::id::EmployeeId,
        task: aai_core::id::TaskId,
        run: &aai_runtime::Run,
        id: aai_tools::ApprovalId,
    ) -> aai_tools::ToolResult {
        let policy = self
            .org
            .get_company(self.company)
            .await
            .unwrap()
            .policy
            .approval_policy;
        let ctx = aai_tools::ToolContext::new(
            run.id,
            ada,
            aai_tools::Workspace::new(self.workspace()).unwrap(),
        )
        .with_company(self.company)
        .with_task(task)
        .with_permissions(permissions_for(&[
            "fs.read".to_string(),
            "fs.write".to_string(),
        ]))
        .with_policy(policy);
        self.registry.invoke_approved(&ctx, id).await
    }
}

#[tokio::test]
async fn a_high_risk_action_holds_the_run_until_a_person_decides() {
    let w = world().await;
    let (ada, task, run, pending) = w.held_delete("Deleted the file as approved.").await;

    assert!(
        w.workspace().join("keep.txt").exists(),
        "the file must still be there"
    );
    assert_eq!(
        w.mock.requests().len(),
        1,
        "the model is not asked to carry on without the decision"
    );
    assert_eq!(
        (pending.status, pending.tool.as_str(), pending.run_id),
        (ApprovalStatus::Pending, "fs.delete", run.id)
    );
    assert_eq!(
        run.state.awaiting_approval.as_ref().unwrap().approval_id,
        pending.id.to_string()
    );

    // Asking again changes nothing while undecided.
    let again = w.dispatcher.work_on(task).await.unwrap();
    assert_eq!(
        (again.run.status, again.task.status),
        (AgentStatus::WaitingForApproval, TaskStatus::Waiting)
    );
    assert_eq!(w.mock.requests().len(), 1);

    // Approved and run once by the approval layer; the engine is told the real result.
    w.registry
        .approvals()
        .approve(pending.id, "owner", None)
        .await
        .unwrap();
    let result = w.run_approved(ada, task, &run, pending.id).await;
    assert_eq!(
        result.status,
        aai_tools::ToolStatus::Success,
        "{}",
        result.render_for_model()
    );
    assert!(!w.workspace().join("keep.txt").exists());
    w.dispatcher
        .engine()
        .resolve_approval(
            run.id,
            &pending.id.to_string(),
            ApprovalResolution::Approved {
                output: tool_output(&result),
            },
        )
        .await
        .unwrap();

    let done = w.dispatcher.work_on(task).await.unwrap();
    assert_eq!(
        (done.run.id, done.run.status, done.task.status),
        (run.id, AgentStatus::Completed, TaskStatus::Completed)
    );
    assert_eq!(
        result_for(&w, 1, "c-fs_delete"),
        Some((result.render_for_model(), false))
    );
    // Exactly one deletion ran, the approved one.
    let audit = w.registry.audit().for_run(run.id).await.unwrap();
    let ran: Vec<_> = audit
        .iter()
        .filter(|a| a.tool == "fs.delete" && a.decision == aai_tools::AuditDecision::Approved)
        .collect();
    assert_eq!(ran.len(), 1);
}

#[tokio::test]
async fn a_rejected_action_is_reported_to_the_employee_and_never_runs() {
    let w = world().await;
    let (_ada, task, run, pending) = w.held_delete("Left the file in place.").await;

    w.registry
        .approvals()
        .reject(pending.id, "owner", Some("we still need it"))
        .await
        .unwrap();
    w.dispatcher
        .engine()
        .resolve_approval(
            run.id,
            &pending.id.to_string(),
            ApprovalResolution::Rejected {
                reason: Some("we still need it".into()),
            },
        )
        .await
        .unwrap();
    let done = w.dispatcher.work_on(task).await.unwrap();

    assert_eq!(done.task.status, TaskStatus::Completed);
    assert!(w.workspace().join("keep.txt").exists());
    let (text, is_error) = result_for(&w, 1, "c-fs_delete").unwrap();
    assert!(
        is_error && text.contains("REJECTED") && text.contains("we still need it"),
        "{text}"
    );
}

#[tokio::test]
async fn the_worker_resumes_a_held_run_once_the_decision_is_recorded() {
    let w = world().await;
    let (_ada, task, run, pending) = w.held_delete("Carried on without deleting.").await;
    let worker = Worker::new(
        w.dispatcher.clone(),
        w.tasks.clone(),
        Arc::new(AtomicBool::new(false)),
        WorkerConfig::default(),
    );

    // Undecided: nothing to pick up.
    let p = worker.pass().await.unwrap();
    assert!(p.started.is_empty() && p.resumed.is_empty(), "{p:?}");

    // Rejected in the approval store only (the engine was never told): the
    // decision is found through the tool layer and the run continues.
    w.registry
        .approvals()
        .reject(pending.id, "owner", Some("not now"))
        .await
        .unwrap();
    assert_eq!(worker.pass().await.unwrap().resumed, vec![task]);
    for _ in 0..500 {
        if worker.running().is_empty() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    assert_eq!(
        w.tasks.get_task(task).await.unwrap().status,
        TaskStatus::Completed
    );
    let (text, _) = result_for(&w, 1, "c-fs_delete").unwrap();
    assert!(
        text.contains("REJECTED") && text.contains("not now"),
        "{text}"
    );
    assert!(w.workspace().join("keep.txt").exists());
    assert_eq!(
        w.dispatcher
            .engine()
            .store()
            .get(run.id)
            .await
            .unwrap()
            .status,
        AgentStatus::Completed
    );
}

#[tokio::test]
async fn an_approved_and_executed_call_is_found_through_the_tool_layer_too() {
    let w = world().await;
    let (ada, task, run, pending) = w.held_delete("Done.").await;
    w.registry
        .approvals()
        .approve(pending.id, "owner", None)
        .await
        .unwrap();
    // Approved but not yet run: still waiting.
    assert!(!w.dispatcher.engine().approval_decided(&run).await.unwrap());
    let result = w.run_approved(ada, task, &run, pending.id).await;
    assert!(result.is_success());

    let done = w.dispatcher.work_on(task).await.unwrap();
    assert_eq!(done.task.status, TaskStatus::Completed);
    let (text, is_error) = result_for(&w, 1, "c-fs_delete").unwrap();
    assert!(!is_error && text.contains("outcome: success"), "{text}");
}

#[tokio::test]
async fn role_grants_never_yield_elevated_permissions() {
    let all: Vec<String> = aai_org::tools::STANDARD
        .iter()
        .map(|s| s.to_string())
        .collect();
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
    let p = permissions_for(&[
        "git".into(),
        "web.search".into(),
        "web.fetch".into(),
        "task.manage".into(),
        "message.send".into(),
    ]);
    for granted in [
        "git.read",
        "git.write",
        "git.push",
        "git.pr",
        "web.search",
        "web.fetch",
        "http.fetch",
        "task.propose",
        "message.send",
    ] {
        assert!(p.has(granted), "{granted}");
    }
    assert_eq!(
        unbacked_tools(&["git".into(), "browser".into(), "deploy".into()]),
        ["browser", "deploy"]
    );
    // The reverse-engineering grant carries exactly its own read-only permission.
    let re = permissions_for(&["re.analyze".into()]);
    assert!(re.has("re.analyze"));
    assert!(!re.has("shell.run") && !re.has("fs.write") && !re.has("re.*"));
}
