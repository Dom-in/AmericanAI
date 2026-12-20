//! Plan, then approve, then execute: an employee whose task needs a plan can
//! only read until a person approves it; changes requested go back to the
//! employee; an approved (or owner-edited) plan opens the gate.

use aai_core::EventBus;
use aai_gateway::*;
use aai_org::{NewCompany, NewEmployee, OrgService, RoleKind};
use aai_router::Router;
use aai_runtime::{AgentStatus, ApprovalResolution, Engine, EngineConfig, Run};
use aai_storage::Db;
use aai_tasks::{NewTask, Priority, TaskService, TaskStatus};
use aai_tools::{BuiltinConfig, ToolRegistry, register_builtins};
use aai_workforce::*;
use serde_json::json;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

struct World {
    tasks: TaskService,
    org: OrgService,
    dispatcher: Dispatcher,
    registry: Arc<ToolRegistry>,
    plan: PlanFirst,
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
    let plan = PlanFirst::new(db.pool().clone());

    let mut registry = ToolRegistry::new(db.pool().clone()).with_events(bus.clone());
    register_builtins(&mut registry, BuiltinConfig::default()).unwrap();
    plan.register(&mut registry).unwrap();
    let registry = Arc::new(registry);
    let tools = Arc::new(RegistryTools::new(
        registry.clone(),
        org.clone(),
        dir.path(),
        Arc::new(AtomicBool::new(false)),
    ));
    let runs = aai_runtime::RunStore::new(&db);
    let gate = Arc::new(plan.gate(tools, tasks.clone(), runs));
    let engine = Engine::new(
        &db,
        bus.clone(),
        Arc::new(RoutedModels::new(&db, router)),
        gate.clone(),
        Arc::new(|_: &Run| None::<String>),
        EngineConfig::default(),
    );
    let dispatcher = Dispatcher::new(tasks.clone(), engine, Arc::new(OrgStaff::new(org.clone())))
        .with_preparer(gate);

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
        plan,
        mock,
        company,
        dir,
    }
}

fn call(id: &str, name: &str, args: serde_json::Value) -> MockStep {
    MockStep::Respond(ChatResponse {
        model: "m".into(),
        message: Message {
            role: Role::Assistant,
            content: vec![ContentPart::ToolCall {
                id: id.into(),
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

fn result_for(w: &World, n: usize, call_id: &str) -> Option<String> {
    w.mock.requests()[n]
        .messages
        .iter()
        .flat_map(|m| m.content.clone())
        .find_map(|p| match p {
            ContentPart::ToolResult {
                call_id: id,
                content,
                ..
            } if id == call_id => Some(content),
            _ => None,
        })
}

fn offered(w: &World, n: usize) -> Vec<String> {
    w.mock.requests()[n]
        .tools
        .iter()
        .map(|t| t.name.clone())
        .collect()
}

impl World {
    async fn task(&self, priority: Priority, effort: Option<f64>) -> aai_core::id::TaskId {
        let mut e = NewEmployee::new(self.company, "Ada", "Developer", RoleKind::Specialist);
        e.profile.tool_permissions = vec!["fs.read".into(), "fs.write".into()];
        let ada = self.org.hire_employee(e).await.unwrap().id;
        let mut new = NewTask::new(self.company, "Restructure the notes");
        new.status = Some(TaskStatus::Ready);
        new.priority = priority;
        new.spec.estimated_effort = effort;
        let t = self.tasks.create_task(new).await.unwrap();
        self.tasks.assign(t.id, ada).await.unwrap();
        t.id
    }

    fn workspace(&self) -> std::path::PathBuf {
        self.dir.path().join(self.company.to_string())
    }

    async fn pending_plan(&self) -> aai_tools::ApprovalRequest {
        let pending = self
            .registry
            .approvals()
            .list_pending(Some(self.company))
            .await
            .unwrap();
        assert_eq!(pending.len(), 1, "{pending:?}");
        assert_eq!(pending[0].tool, PLAN_SUBMIT);
        pending[0].clone()
    }

    /// Approve and run the held submission once, as the application does.
    async fn approve(
        &self,
        run: &Run,
        task: aai_core::id::TaskId,
        req: &aai_tools::ApprovalRequest,
    ) {
        self.registry
            .approvals()
            .approve(req.id, "user:owner", None)
            .await
            .unwrap();
        let ctx = aai_tools::ToolContext::new(
            run.id,
            req.employee_id,
            aai_tools::Workspace::new(self.workspace()).unwrap(),
        )
        .with_company(self.company)
        .with_task(task)
        .with_permissions(permissions_for(&["fs.read".to_string()]));
        let result = self.registry.invoke_approved(&ctx, req.id).await;
        assert_eq!(
            result.status,
            aai_tools::ToolStatus::Success,
            "{}",
            result.render_for_model()
        );
        self.dispatcher
            .engine()
            .resolve_approval(
                run.id,
                &req.id.to_string(),
                ApprovalResolution::Approved {
                    output: tool_output(&result),
                },
            )
            .await
            .unwrap();
    }
}

fn plan_call(id: &str) -> MockStep {
    call(
        id,
        "plan_submit",
        json!({"summary": "Split the notes into two files.", "steps": ["Read notes.md", "Write a.md and b.md"], "files": ["notes.md"]}),
    )
}

#[tokio::test]
async fn nothing_but_reading_runs_until_a_person_approves_the_plan() {
    let w = world().await;
    w.plan
        .store()
        .set_mode(
            PlanScope::Company(w.company),
            Some(PlanFirstMode::Always),
            "user:owner",
        )
        .await
        .unwrap();
    let task = w.task(Priority::Normal, None).await;
    w.mock
        .push(call(
            "w1",
            "fs_write",
            json!({"path": "a.md", "content": "x"}),
        ))
        .push(plan_call("p1"));
    let out = w.dispatcher.work_on(task).await.unwrap();
    assert_eq!(out.run.status, AgentStatus::WaitingForApproval);

    // Only read-only tools and plan_submit were offered; the write was refused in code.
    let tools = offered(&w, 0);
    assert!(
        tools.contains(&"fs_read".to_string()) && tools.contains(&"plan_submit".to_string()),
        "{tools:?}"
    );
    assert!(!tools.contains(&"fs_write".to_string()), "{tools:?}");
    assert!(result_for(&w, 1, "w1").unwrap().contains("plan_required"));
    assert!(!w.workspace().join("a.md").exists());
    let system = w.mock.requests()[0].system.clone().unwrap_or_default();
    assert!(system.contains(PLAN_FIRST_BEGIN) && system.contains("plan_submit"));

    // Request changes: a rejection with a note, read by the employee.
    let first = w.pending_plan().await;
    assert!(
        first
            .summary
            .starts_with("Plan for approval: Split the notes")
    );
    w.registry
        .approvals()
        .reject(first.id, "user:owner", Some("Keep a backup of notes.md"))
        .await
        .unwrap();
    w.dispatcher
        .engine()
        .resolve_approval(
            out.run.id,
            &first.id.to_string(),
            ApprovalResolution::Rejected {
                reason: Some("Keep a backup of notes.md".into()),
            },
        )
        .await
        .unwrap();
    w.mock.push(plan_call("p2"));
    let again = w.dispatcher.work_on(task).await.unwrap();
    assert_eq!(again.run.status, AgentStatus::WaitingForApproval);
    assert!(result_for(&w, 2, "p1").unwrap().contains("Keep a backup"));
    assert!(!w.plan.store().has_approved_plan(task).await.unwrap());

    // The owner edits the plan, then approves: the employee is told the edit.
    let second = w.pending_plan().await;
    w.plan
        .store()
        .save_edit(
            &second.id.to_string(),
            task,
            out.run.id,
            "1. Copy notes.md to notes.bak\n2. Split it",
            "user:owner",
        )
        .await
        .unwrap();
    w.approve(&again.run, task, &second).await;
    assert!(w.plan.store().has_approved_plan(task).await.unwrap());
    w.mock
        .push(call(
            "w2",
            "fs_write",
            json!({"path": "a.md", "content": "x"}),
        ))
        .push(MockStep::Text("Done.".into()));
    let done = w.dispatcher.work_on(task).await.unwrap();
    assert_eq!(done.task.status, TaskStatus::Completed);
    let n = w.mock.requests().len();
    assert!(
        result_for(&w, n - 2, "p2")
            .unwrap()
            .contains("Copy notes.md to notes.bak")
    );
    assert!(
        w.workspace().join("a.md").exists(),
        "the write ran after approval"
    );
    let tools = offered(&w, n - 1);
    assert!(tools.contains(&"fs_write".to_string()) && !tools.contains(&"plan_submit".to_string()));
    // Editing after approval is refused.
    assert!(
        w.plan
            .store()
            .save_edit(
                &second.id.to_string(),
                task,
                out.run.id,
                "other",
                "user:owner"
            )
            .await
            .is_err()
    );
}

#[tokio::test]
async fn the_most_specific_option_wins_and_large_means_effort_or_critical() {
    let w = world().await;
    let store = w.plan.store();
    let large = PlanFirstMode::Large {
        min_effort: Some(8.0),
    };
    store
        .set_mode(PlanScope::Company(w.company), Some(large), "user:owner")
        .await
        .unwrap();
    let small = w.task(Priority::Normal, Some(2.0)).await;
    let big = w.task(Priority::Normal, Some(8.0)).await;
    let urgent = w.task(Priority::Critical, None).await;
    for (task, expected) in [(small, false), (big, true), (urgent, true)] {
        let t = w.tasks.get_task(task).await.unwrap();
        assert_eq!(
            plan_required(w.plan.mode_for(&t).await.unwrap(), &t),
            expected,
            "{}",
            t.id
        );
    }
    // Per task beats per employee beats per company.
    let t = w.tasks.get_task(small).await.unwrap();
    store
        .set_mode(
            PlanScope::Employee(t.assignee.unwrap()),
            Some(PlanFirstMode::Always),
            "user:owner",
        )
        .await
        .unwrap();
    assert_eq!(w.plan.mode_for(&t).await.unwrap(), PlanFirstMode::Always);
    store
        .set_mode(
            PlanScope::Task(small),
            Some(PlanFirstMode::Off),
            "user:owner",
        )
        .await
        .unwrap();
    assert_eq!(w.plan.mode_for(&t).await.unwrap(), PlanFirstMode::Off);
    store
        .set_mode(PlanScope::Task(small), None, "user:owner")
        .await
        .unwrap();
    assert_eq!(w.plan.mode_for(&t).await.unwrap(), PlanFirstMode::Always);
    assert!(
        store
            .set_mode(
                PlanScope::Company(w.company),
                Some(PlanFirstMode::Large {
                    min_effort: Some(-1.0)
                }),
                "user:owner"
            )
            .await
            .is_err()
    );
}

#[tokio::test]
async fn without_plan_first_the_tool_is_not_offered_and_work_is_unchanged() {
    let w = world().await;
    let task = w.task(Priority::Normal, None).await;
    w.mock
        .push(plan_call("p1"))
        .push(call(
            "w1",
            "fs_write",
            json!({"path": "a.md", "content": "x"}),
        ))
        .push(MockStep::Text("Done.".into()));
    let out = w.dispatcher.work_on(task).await.unwrap();
    assert_eq!(out.task.status, TaskStatus::Completed);
    assert!(!offered(&w, 0).contains(&"plan_submit".to_string()));
    assert!(
        result_for(&w, 1, "p1")
            .unwrap()
            .contains("no plan is needed")
    );
    assert!(w.workspace().join("a.md").exists());
    let system = w.mock.requests()[0].system.clone().unwrap_or_default();
    assert!(!system.contains(PLAN_FIRST_BEGIN));
}

#[tokio::test]
async fn a_plan_submission_never_runs_without_a_person() {
    let w = world().await;
    w.plan
        .store()
        .set_mode(
            PlanScope::Company(w.company),
            Some(PlanFirstMode::Always),
            "user:owner",
        )
        .await
        .unwrap();
    let task = w.task(Priority::Normal, None).await;
    // Even under the most permissive policy the call is held.
    let mut policy = w.org.get_company(w.company).await.unwrap().policy;
    policy.approval_policy = aai_core::ApprovalPolicy::AllowWithinLimits;
    w.org
        .update_company(
            w.company,
            aai_org::CompanyPatch {
                policy: Some(policy),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    w.mock.push(plan_call("p1"));
    let out = w.dispatcher.work_on(task).await.unwrap();
    assert_eq!(out.run.status, AgentStatus::WaitingForApproval);
    // Called directly (no approval row), the tool refuses and opens nothing.
    let ctx = aai_tools::ToolContext::new(
        out.run.id,
        out.run.employee_id,
        aai_tools::Workspace::new(w.workspace()).unwrap(),
    )
    .with_task(task)
    .with_permissions(permissions_for(&["fs.read".to_string()]));
    let tool = w.registry.get(PLAN_SUBMIT).unwrap();
    let direct = tool
        .execute(&ctx, json!({"summary": "x", "steps": ["y"]}))
        .await;
    assert!(direct.is_err());
    assert!(!w.plan.store().has_approved_plan(task).await.unwrap());
}
