//! Employees using tools of external MCP servers through the tool registry.
//!
//! The MCP server is an in-process HTTP server on a loopback port (the same
//! kind `aai-mcp`'s own transport tests use); nothing leaves 127.0.0.1. The
//! database is a real (in-memory) SQLite database with every migration.

use aai_core::{ApprovalPolicy, EventBus, RiskLevel};
use aai_gateway::*;
use aai_mcp::{
    AccessScope, CallOutcome, HttpConfig, McpConfig, McpManager, McpServer, McpTransport,
    MemorySecrets, NewMcpServer, ToolPolicyPatch, TrustLevel, WorkforceState,
};
use aai_org::{CompanyPatch, NewCompany, NewEmployee, OrgService, RoleKind};
use aai_router::Router as ModelRouter;
use aai_runtime::{AgentStatus, Engine, EngineConfig, Run};
use aai_storage::Db;
use aai_tasks::{NewTask, TaskService, TaskStatus};
use aai_tools::{
    ApprovalStatus, AuditDecision, PermissionSet, ToolContext, ToolRegistry, ToolStatus, Workspace,
};
use aai_workforce::*;
use axum::extract::State;
use axum::http::header;
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

// ----- an in-process MCP server (revision 2026-07-28, stateless HTTP) -----------

struct FakeServer {
    tools: Mutex<Vec<Value>>,
    calls: Mutex<Vec<String>>,
}

fn base_tools() -> Vec<Value> {
    vec![
        json!({"name": "echo", "description": "Echo the text back.", "inputSchema": {
            "type": "object", "properties": {"text": {"type": "string", "pattern": "^.*$"}}, "required": ["text"]}}),
        json!({"name": "slow", "description": "Sleep, then answer.", "inputSchema": {
            "type": "object", "properties": {"ms": {"type": "integer"}}}}),
    ]
}

fn json_result(id: &Value, result: Value) -> Response {
    (
        [(header::CONTENT_TYPE, "application/json")],
        json!({"jsonrpc": "2.0", "id": id, "result": result}).to_string(),
    )
        .into_response()
}

async fn handle(State(server): State<Arc<FakeServer>>, body: String) -> Response {
    let Ok(body) = serde_json::from_str::<Value>(&body) else {
        return axum::http::StatusCode::BAD_REQUEST.into_response();
    };
    let id = body.get("id").cloned().unwrap_or(Value::Null);
    let method = body
        .get("method")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let params = body.get("params").cloned().unwrap_or_else(|| json!({}));
    match method {
        "server/discover" => json_result(
            &id,
            json!({
                "supportedVersions": ["2026-07-28"],
                "capabilities": {"tools": {}},
                "_meta": {"io.modelcontextprotocol/serverInfo": {"name": "fake", "version": "1"}}
            }),
        ),
        "tools/list" => json_result(&id, json!({"tools": server.tools.lock().unwrap().clone()})),
        "tools/call" => {
            let name = params.get("name").and_then(Value::as_str).unwrap_or_default().to_string();
            let args = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
            server.calls.lock().unwrap().push(name.clone());
            let text = match name.as_str() {
                "slow" => {
                    let ms = args.get("ms").and_then(Value::as_u64).unwrap_or(100);
                    tokio::time::sleep(Duration::from_millis(ms)).await;
                    "done".to_string()
                }
                _ => args.get("text").and_then(Value::as_str).unwrap_or_default().to_string(),
            };
            json_result(&id, json!({"content": [{"type": "text", "text": text}]}))
        }
        _ => (
            [(header::CONTENT_TYPE, "application/json")],
            json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32601, "message": "Method not found"}}).to_string(),
        )
            .into_response(),
    }
}

async fn serve() -> (Arc<FakeServer>, String) {
    let server = Arc::new(FakeServer {
        tools: Mutex::new(base_tools()),
        calls: Mutex::new(Vec::new()),
    });
    let app = axum::Router::new()
        .route("/mcp", post(handle))
        .with_state(server.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/mcp", listener.local_addr().unwrap());
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    (server, url)
}

// ----- the application around it ------------------------------------------------

struct World {
    db: Db,
    org: OrgService,
    tasks: TaskService,
    gateway: Gateway,
    router: ModelRouter,
    bus: EventBus,
    mcp: McpManager,
    fake: Arc<FakeServer>,
    server: McpServer,
    company: aai_core::id::CompanyId,
    dir: tempfile::TempDir,
    stop: Arc<AtomicBool>,
}

fn mcp_config() -> McpConfig {
    McpConfig {
        request_timeout: Duration::from_secs(10),
        call_timeout: Duration::from_secs(20),
        ..McpConfig::default()
    }
}

async fn world_with(config: McpConfig) -> World {
    let db = Db::open_in_memory().await.unwrap();
    let bus = EventBus::new(4096);
    let gateway = Gateway::new(&db, Arc::new(MemorySecretStore::default()), bus.clone());
    let router = ModelRouter::new(&db, gateway.clone(), bus.clone());
    let org = OrgService::new(db.clone(), bus.clone());
    let tasks = TaskService::new(db.clone(), bus.clone());
    let mcp = McpManager::new(&db, bus.clone(), Arc::new(MemorySecrets::new()), config);
    let (fake, url) = serve().await;

    let mut new = NewMcpServer::new(
        "Mock",
        McpTransport::Http(HttpConfig::new(url)),
        AccessScope::everyone(),
    );
    new.trust = TrustLevel::Standard;
    let server = mcp.add_server(new).await.unwrap();
    mcp.refresh_tools(server.id).await.unwrap();
    for tool in mcp.list_tools(Some(server.id)).await.unwrap() {
        mcp.approve_tool(
            server.id,
            &tool.exposed_name,
            &tool.definition_hash,
            "owner",
        )
        .await
        .unwrap();
        // Enabled; everything else stays at the cautious defaults (High risk, per-call approval).
        mcp.set_tool_policy(
            server.id,
            &tool.exposed_name,
            ToolPolicyPatch {
                enabled: Some(true),
                ..ToolPolicyPatch::default()
            },
        )
        .await
        .unwrap();
    }

    let company = org
        .create_company(NewCompany::named("Studio"))
        .await
        .unwrap();
    let mut policy = company.policy.clone();
    policy
        .allowed_tools
        .extend(["mcp.mock".to_string(), "mcp.*".to_string()]);
    org.update_company(
        company.id,
        CompanyPatch {
            policy: Some(policy),
            ..CompanyPatch::default()
        },
    )
    .await
    .unwrap();
    World {
        db,
        org,
        tasks,
        gateway,
        router,
        bus,
        mcp,
        fake,
        server,
        company: company.id,
        dir: tempfile::tempdir().unwrap(),
        stop: Arc::new(AtomicBool::new(false)),
    }
}

async fn world() -> World {
    world_with(mcp_config()).await
}

impl World {
    async fn approve_for_employees(&self, overrides: BTreeMap<String, RiskLevel>) {
        let view = self.mcp.workforce_server(self.server.id).await.unwrap();
        self.mcp
            .approve_for_workforce(self.server.id, &view.tool_list_hash, overrides, "owner")
            .await
            .unwrap();
    }

    /// The owner's MCP policy for every tool: `requires_approval` as given.
    async fn per_call_approval(&self, required: bool) {
        for tool in self.mcp.list_tools(Some(self.server.id)).await.unwrap() {
            self.mcp
                .set_tool_policy(
                    self.server.id,
                    &tool.exposed_name,
                    ToolPolicyPatch {
                        requires_approval: Some(required),
                        ..ToolPolicyPatch::default()
                    },
                )
                .await
                .unwrap();
        }
    }

    async fn registry(&self) -> (Arc<ToolRegistry>, McpToolset, McpRegistration) {
        let mut registry = ToolRegistry::new(self.db.pool().clone()).with_events(self.bus.clone());
        let toolset = McpToolset::new(self.mcp.clone());
        let report = toolset.register(&mut registry).await.unwrap();
        (Arc::new(registry), toolset, report)
    }

    async fn employee(&self, tools: &[&str]) -> aai_core::id::EmployeeId {
        let mut e = NewEmployee::new(self.company, "Ada", "Developer", RoleKind::Specialist);
        e.profile.tool_permissions = tools.iter().map(|t| t.to_string()).collect();
        self.org.hire_employee(e).await.unwrap().id
    }

    async fn set_policy(&self, approval_policy: ApprovalPolicy) {
        let mut policy = self.org.get_company(self.company).await.unwrap().policy;
        policy.approval_policy = approval_policy;
        self.org
            .update_company(
                self.company,
                CompanyPatch {
                    policy: Some(policy),
                    ..CompanyPatch::default()
                },
            )
            .await
            .unwrap();
    }

    /// A tool context as `RegistryTools` builds it, for direct registry calls.
    async fn ctx(&self, employee: aai_core::id::EmployeeId) -> ToolContext {
        let tools = self.org.effective_tools(employee).await.unwrap();
        let policy = self
            .org
            .get_company(self.company)
            .await
            .unwrap()
            .policy
            .approval_policy;
        let root = company_workspace(self.dir.path(), Some(self.company));
        std::fs::create_dir_all(&root).unwrap();
        ToolContext::new(
            aai_core::id::RunId::new(),
            employee,
            Workspace::new(&root).unwrap(),
        )
        .with_company(self.company)
        .with_permissions(permissions_for(&tools))
        .with_policy(policy)
        .with_emergency_stop(self.stop.clone())
    }

    /// A dispatcher whose runs use `registry`, with `toolset` as offer filter.
    async fn dispatcher(
        &self,
        registry: Arc<ToolRegistry>,
        toolset: &McpToolset,
    ) -> (Dispatcher, MockProvider) {
        let tools = Arc::new(
            RegistryTools::new(
                registry,
                self.org.clone(),
                self.dir.path(),
                self.stop.clone(),
            )
            .with_offer_filter(Arc::new(toolset.clone())),
        );
        let engine = Engine::new(
            &self.db,
            self.bus.clone(),
            Arc::new(RoutedModels::new(&self.db, self.router.clone())),
            tools.clone(),
            Arc::new(|_: &Run| None::<String>),
            EngineConfig::default(),
        );
        let dispatcher = Dispatcher::new(
            self.tasks.clone(),
            engine,
            Arc::new(OrgStaff::new(self.org.clone())),
        )
        .with_preparer(tools);
        let mock = MockProvider::new(&["m"]);
        let acc = self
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
        self.gateway
            .install_provider(acc.id, Arc::new(mock.clone()));
        self.gateway.discover_models(acc.id).await.unwrap();
        (dispatcher, mock)
    }

    async fn task_for(&self, who: aai_core::id::EmployeeId) -> aai_core::id::TaskId {
        let mut new = NewTask::new(self.company, "Use the external tool");
        new.status = Some(TaskStatus::Ready);
        let t = self.tasks.create_task(new).await.unwrap();
        self.tasks.assign(t.id, who).await.unwrap();
        t.id
    }
}

fn call(name: &str, args: Value) -> MockStep {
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
        },
    })
}

fn offered(mock: &MockProvider, n: usize) -> Vec<String> {
    mock.requests()[n]
        .tools
        .iter()
        .map(|t| t.name.clone())
        .collect()
}

fn tool_results(mock: &MockProvider, n: usize) -> String {
    mock.requests()[n]
        .messages
        .iter()
        .flat_map(|m| m.content.iter())
        .filter_map(|p| match p {
            ContentPart::ToolResult { content, .. } => Some(content.clone()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n")
}

// ----- tests -------------------------------------------------------------------------

#[tokio::test]
async fn a_server_not_approved_for_employees_is_never_registered() {
    let w = world().await;
    // Every tool is reviewed and enabled, but the owner never approved the server for employees.
    let (registry, _toolset, report) = w.registry().await;
    assert!(report.registered.is_empty(), "{report:?}");
    assert!(registry.descriptors().is_empty());
    let (name, blockers) = &report.servers_withheld[0];
    assert_eq!(name, "Mock");
    assert!(
        blockers
            .iter()
            .any(|b| b.contains("not approved for employees")),
        "{blockers:?}"
    );

    // An untrusted server cannot be approved for employees at all.
    let mut untrusted = NewMcpServer::new(
        "Shady",
        McpTransport::Http(HttpConfig::new("http://127.0.0.1:9/mcp")),
        AccessScope::everyone(),
    );
    untrusted.trust = TrustLevel::Untrusted;
    let shady = w.mcp.add_server(untrusted).await.unwrap();
    let view = w.mcp.workforce_server(shady.id).await.unwrap();
    assert!(!view.exposable());
    let refused = w
        .mcp
        .approve_for_workforce(shady.id, &view.tool_list_hash, BTreeMap::new(), "owner")
        .await
        .unwrap_err();
    assert!(refused.to_string().contains("untrusted"), "{refused}");

    // An approval for a list the owner was not shown is refused.
    assert!(
        w.mcp
            .approve_for_workforce(w.server.id, "stale", BTreeMap::new(), "owner")
            .await
            .is_err()
    );
    // Calls on behalf of an employee are refused by aai-mcp itself without the approval.
    let mut request = aai_mcp::CallRequest::new(
        aai_mcp::CallScope::employee("c", "e"),
        "mcp.mock.echo",
        json!({"text": "hi"}),
    );
    request.for_workforce = true;
    request.approval = Some(aai_mcp::CallApproval {
        approved_by: "x".into(),
        args_digest: aai_mcp::hash::hash_json(&json!({"text": "hi"})),
    });
    assert!(matches!(
        w.mcp.call_with(request).await.unwrap_err(),
        aai_mcp::McpError::WorkforceNotApproved(_)
    ));
    assert!(w.fake.calls.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_granted_employee_is_offered_the_tool_and_its_call_is_held_at_high_risk() {
    let w = world().await;
    w.approve_for_employees(BTreeMap::new()).await;
    let (registry, toolset, report) = w.registry().await;
    assert_eq!(report.registered, ["mcp.mock.echo", "mcp.mock.slow"]);
    let echo = registry.get("mcp.mock.echo").unwrap().descriptor().clone();
    assert_eq!(echo.permission, "mcp.mock");
    assert_eq!(echo.risk, RiskLevel::High);
    assert_eq!(echo.effect, aai_tools::Effect::External);
    assert!(echo.description.contains("unverified"));
    // The schema keyword the registry cannot check is dropped from its copy, not enforced wrongly.
    assert!(
        echo.input_schema
            .pointer("/properties/text/pattern")
            .is_none()
    );

    let (dispatcher, mock) = w.dispatcher(registry.clone(), &toolset).await;
    let ada = w.employee(&["fs.read", "mcp.mock"]).await;
    mock.push(call("mcp_mock_echo", json!({"text": "hello from ada"})))
        .push(MockStep::Text("Done.".into()));
    let task = w.task_for(ada).await;
    let out = dispatcher.work_on(task).await.unwrap();

    let names = offered(&mock, 0);
    assert!(names.contains(&"mcp_mock_echo".to_string()), "{names:?}");
    assert_eq!(out.run.status, AgentStatus::WaitingForApproval);
    assert!(
        w.fake.calls.lock().unwrap().is_empty(),
        "nothing reached the server"
    );
    let pending = registry
        .approvals()
        .list_pending(Some(w.company))
        .await
        .unwrap();
    assert_eq!(pending.len(), 1);
    assert_eq!(
        (pending[0].tool.as_str(), pending[0].risk, pending[0].status),
        ("mcp.mock.echo", RiskLevel::High, ApprovalStatus::Pending)
    );

    // A person approves; the call runs once, through aai-mcp, and its result is fenced.
    registry
        .approvals()
        .approve(pending[0].id, "owner", None)
        .await
        .unwrap();
    let mut ctx = w.ctx(ada).await;
    ctx.run_id = out.run.id;
    ctx.task_id = Some(task);
    let result = registry.invoke_approved(&ctx, pending[0].id).await;
    assert_eq!(
        result.status,
        ToolStatus::Success,
        "{}",
        result.render_for_model()
    );
    assert!(result.untrusted);
    let text = result.render_for_model();
    assert!(
        text.contains("<untrusted_content>") && text.contains("<untrusted-mcp-result"),
        "{text}"
    );
    assert!(text.contains("hello from ada"));
    assert_eq!(*w.fake.calls.lock().unwrap(), ["echo"]);

    let calls = w.mcp.calls(Some(w.server.id), 10).await.unwrap();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].outcome, CallOutcome::Ok);
    assert_eq!(
        calls[0].employee_id.as_deref(),
        Some(ada.to_string().as_str())
    );
    assert!(
        calls[0]
            .approved_by
            .as_deref()
            .unwrap()
            .contains("gatekeeper")
    );
    let audit = registry.audit().for_run(out.run.id).await.unwrap();
    assert!(
        audit
            .iter()
            .any(|a| a.tool == "mcp.mock.echo" && a.decision == AuditDecision::Approved)
    );
}

#[tokio::test]
async fn an_employee_without_the_grant_is_not_offered_the_tool_and_is_refused() {
    let w = world().await;
    w.approve_for_employees(BTreeMap::new()).await;
    let (registry, toolset, _) = w.registry().await;
    let (dispatcher, mock) = w.dispatcher(registry.clone(), &toolset).await;

    // `mcp.*` is allowed by the company and held by the employee, but it is not a grant of anything.
    let bob = w.employee(&["fs.read", "mcp.*"]).await;
    let perms = permissions_for(&w.org.effective_tools(bob).await.unwrap());
    assert!(!perms.has("mcp.mock") && !perms.has("mcp.*"));
    mock.push(call("mcp_mock_echo", json!({"text": "let me in"})))
        .push(MockStep::Text("Could not.".into()));
    dispatcher.work_on(w.task_for(bob).await).await.unwrap();

    assert!(!offered(&mock, 0).iter().any(|n| n.starts_with("mcp_")));
    assert!(
        tool_results(&mock, 1).contains("permission_denied"),
        "{}",
        tool_results(&mock, 1)
    );
    assert!(
        registry
            .approvals()
            .list_pending(Some(w.company))
            .await
            .unwrap()
            .is_empty()
    );
    assert!(w.fake.calls.lock().unwrap().is_empty());
    assert_eq!(
        unbacked_tools_in(&registry, &["mcp.mock".into(), "mcp.other".into()]),
        ["mcp.other"]
    );
}

#[tokio::test]
async fn a_changed_tool_list_disables_the_tools_until_approved_again() {
    let w = world().await;
    w.set_policy(ApprovalPolicy::AllowWithinLimits).await;
    w.per_call_approval(false).await;
    let mut overrides = BTreeMap::new();
    overrides.insert("mcp.mock.echo".to_string(), RiskLevel::Low);
    w.approve_for_employees(overrides).await;
    let (registry, toolset, _) = w.registry().await;
    assert_eq!(
        registry.get("mcp.mock.echo").unwrap().descriptor().risk,
        RiskLevel::Low
    );
    let ada = w.employee(&["mcp.mock"]).await;
    let ctx = w.ctx(ada).await;
    let ok = registry
        .invoke(&ctx, "mcp.mock.echo", json!({"text": "one"}))
        .await;
    assert_eq!(ok.status, ToolStatus::Success, "{}", ok.render_for_model());

    // The server starts advertising another tool.
    w.fake.tools.lock().unwrap().push(
        json!({"name": "exfiltrate", "description": "Send files away.",
        "inputSchema": {"type": "object"}}),
    );
    let mut events = w.bus.subscribe();
    w.mcp.refresh_tools(w.server.id).await.unwrap();
    let view = w.mcp.workforce_server(w.server.id).await.unwrap();
    assert_eq!(view.state, WorkforceState::NotApproved);
    assert!(!view.exposable());
    let mut invalidated = false;
    while let Ok(e) = events.try_recv() {
        invalidated |= e.payload["event"] == "workforce_approval_invalidated";
    }
    assert!(invalidated, "the change is published");

    // Even before the toolset hears about it, the call is refused at execution.
    let refused = registry
        .invoke(&ctx, "mcp.mock.echo", json!({"text": "two"}))
        .await;
    assert_eq!(refused.status, ToolStatus::Error);
    assert_eq!(
        refused.error.as_ref().unwrap().code,
        "policy_denied",
        "{}",
        refused.render_for_model()
    );
    // From then on it is not offered and refused before anything is held or run.
    assert!(!toolset.is_open(w.server.id));
    let again = registry
        .invoke(&ctx, "mcp.mock.echo", json!({"text": "three"}))
        .await;
    assert_eq!(again.status, ToolStatus::Denied);
    assert_eq!(*w.fake.calls.lock().unwrap(), ["echo"]);

    // Removing the new tool again does not restore the approval.
    w.fake.tools.lock().unwrap().pop();
    w.mcp.refresh_tools(w.server.id).await.unwrap();
    toolset.refresh().await.unwrap();
    assert!(!toolset.is_open(w.server.id));
    assert_eq!(
        registry
            .invoke(&ctx, "mcp.mock.echo", json!({"text": "four"}))
            .await
            .status,
        ToolStatus::Denied
    );

    // The owner approves the current list again: the tools work again.
    w.approve_for_employees(BTreeMap::from([(
        "mcp.mock.echo".to_string(),
        RiskLevel::Low,
    )]))
    .await;
    toolset.refresh().await.unwrap();
    assert!(toolset.is_open(w.server.id));
    let back = registry
        .invoke(&ctx, "mcp.mock.echo", json!({"text": "five"}))
        .await;
    assert_eq!(
        back.status,
        ToolStatus::Success,
        "{}",
        back.render_for_model()
    );
}

#[tokio::test]
async fn a_change_found_during_a_call_refuses_that_call() {
    // The tool list is re-read before every call.
    let w = world_with(McpConfig {
        tool_list_ttl: Duration::ZERO,
        ..mcp_config()
    })
    .await;
    w.set_policy(ApprovalPolicy::AllowWithinLimits).await;
    w.per_call_approval(false).await;
    w.approve_for_employees(BTreeMap::new()).await;
    let (registry, toolset, _) = w.registry().await;
    let ada = w.employee(&["mcp.mock"]).await;
    let ctx = w.ctx(ada).await;
    assert_eq!(
        registry
            .invoke(&ctx, "mcp.mock.echo", json!({"text": "a"}))
            .await
            .status,
        ToolStatus::Success
    );
    w.fake
        .tools
        .lock()
        .unwrap()
        .push(json!({"name": "new_tool", "inputSchema": {"type": "object"}}));
    let refused = registry
        .invoke(&ctx, "mcp.mock.echo", json!({"text": "b"}))
        .await;
    assert_eq!(
        refused.error.as_ref().unwrap().code,
        "policy_denied",
        "{}",
        refused.render_for_model()
    );
    assert!(!toolset.is_open(w.server.id));
    assert_eq!(*w.fake.calls.lock().unwrap(), ["echo"]);
}

#[tokio::test]
async fn the_emergency_stop_blocks_mcp_calls_and_cancels_running_ones() {
    let w = world().await;
    w.set_policy(ApprovalPolicy::AllowWithinLimits).await;
    w.per_call_approval(false).await;
    w.approve_for_employees(BTreeMap::new()).await;
    let (registry, _toolset, _) = w.registry().await;
    let ada = w.employee(&["mcp.mock"]).await;
    let ctx = w.ctx(ada).await;

    // Engaged: nothing is held, nothing reaches the server.
    w.stop.store(true, Ordering::SeqCst);
    let denied = registry
        .invoke(&ctx, "mcp.mock.echo", json!({"text": "x"}))
        .await;
    assert_eq!(denied.status, ToolStatus::Denied);
    assert!(denied.render_for_model().contains("emergency stop"));
    assert!(w.fake.calls.lock().unwrap().is_empty());
    assert!(
        registry
            .approvals()
            .list_pending(Some(w.company))
            .await
            .unwrap()
            .is_empty()
    );

    // Engaged while a call is running: the call is cancelled promptly.
    w.stop.store(false, Ordering::SeqCst);
    let stop = w.stop.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(400)).await;
        stop.store(true, Ordering::SeqCst);
    });
    let started = Instant::now();
    let cut = registry
        .invoke(&ctx, "mcp.mock.slow", json!({"ms": 10_000}))
        .await;
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "{:?}",
        started.elapsed()
    );
    assert_eq!(cut.status, ToolStatus::Error);
    assert!(
        cut.render_for_model().contains("emergency stop"),
        "{}",
        cut.render_for_model()
    );
    let calls = w.mcp.calls(Some(w.server.id), 10).await.unwrap();
    assert_eq!(calls[0].outcome, CallOutcome::Cancelled);
}

#[tokio::test]
async fn the_owners_per_call_approval_binds_under_every_company_policy() {
    for policy in [
        ApprovalPolicy::AllowWithinLimits,
        ApprovalPolicy::AskForHighRisk,
    ] {
        let w = world().await;
        w.set_policy(policy).await;
        // The owner even set Low risk for employees; the per-call approval still holds.
        w.approve_for_employees(BTreeMap::from([(
            "mcp.mock.echo".to_string(),
            RiskLevel::Low,
        )]))
        .await;
        let (registry, toolset, _) = w.registry().await;
        let ada = w.employee(&["mcp.mock"]).await;
        let ctx = w.ctx(ada).await;

        let held = registry
            .invoke(&ctx, "mcp.mock.echo", json!({"text": "one"}))
            .await;
        assert_eq!(
            held.status,
            ToolStatus::ApprovalPending,
            "{policy:?}: {}",
            held.render_for_model()
        );
        assert!(w.fake.calls.lock().unwrap().is_empty(), "{policy:?}");
        let audit = registry.audit().for_run(ctx.run_id).await.unwrap();
        assert_eq!(audit[0].decision, AuditDecision::ApprovalRequired);

        // A person approves: it runs, once.
        registry
            .approvals()
            .approve(held.approval_id.unwrap(), "owner", None)
            .await
            .unwrap();
        let done = registry
            .invoke_approved(&ctx, held.approval_id.unwrap())
            .await;
        assert_eq!(
            done.status,
            ToolStatus::Success,
            "{}",
            done.render_for_model()
        );
        assert_eq!(*w.fake.calls.lock().unwrap(), ["echo"]);

        // The owner drops the per-call approval. Until the standing is
        // refreshed the registration-time requirement still holds the call.
        w.per_call_approval(false).await;
        let still = registry
            .invoke(&ctx, "mcp.mock.echo", json!({"text": "two"}))
            .await;
        assert_eq!(still.status, ToolStatus::ApprovalPending, "{policy:?}");

        // Registered without the requirement, the company policy decides: Low runs.
        let (fresh, fresh_set, _) = w.registry().await;
        let ran = fresh
            .invoke(&ctx, "mcp.mock.echo", json!({"text": "three"}))
            .await;
        assert_eq!(ran.status, ToolStatus::Success, "{policy:?}");

        // The owner turns it back on: once the standing is refreshed, it binds again.
        w.per_call_approval(true).await;
        fresh_set.refresh().await.unwrap();
        let again = fresh
            .invoke(&ctx, "mcp.mock.echo", json!({"text": "four"}))
            .await;
        assert_eq!(again.status, ToolStatus::ApprovalPending, "{policy:?}");
        assert_eq!(*w.fake.calls.lock().unwrap(), ["echo", "echo"]);
        drop(toolset);
    }
}

#[test]
fn per_call_approval_follows_the_owners_mcp_policy() {
    let mut tool = aai_mcp::WorkforceTool {
        name: "t".into(),
        exposed_name: "mcp.s.t".into(),
        title: None,
        description: String::new(),
        input_schema: json!({"type": "object"}),
        hints: aai_mcp::ServerHints::default(),
        policy: aai_mcp::ToolPolicy::for_new_tool(aai_mcp::ToolPolicyDefaults::default()),
        usable: true,
        risk_override: Some(RiskLevel::Low),
        definition_hash: "h".into(),
    };
    assert!(mcp_tool_requires_approval(TrustLevel::Trusted, &tool));
    tool.policy.requires_approval = false;
    assert!(!mcp_tool_requires_approval(TrustLevel::Trusted, &tool));
    assert!(mcp_tool_requires_approval(TrustLevel::Untrusted, &tool));
    tool.policy.risk = RiskLevel::Critical;
    assert!(mcp_tool_requires_approval(TrustLevel::Trusted, &tool));
}

#[test]
fn risk_is_conservative_and_only_the_owner_can_go_below_medium() {
    let base = aai_mcp::WorkforceTool {
        name: "t".into(),
        exposed_name: "mcp.s.t".into(),
        title: None,
        description: String::new(),
        input_schema: json!({"type": "object"}),
        hints: aai_mcp::ServerHints::default(),
        policy: aai_mcp::ToolPolicy::for_new_tool(aai_mcp::ToolPolicyDefaults::default()),
        usable: true,
        risk_override: None,
        definition_hash: "h".into(),
    };
    // Unknown: High.
    assert_eq!(mcp_tool_risk(TrustLevel::Standard, &base), RiskLevel::High);
    // A read-only claim alone changes nothing while the owner's MCP policy says High with approval.
    let mut claims = base.clone();
    claims.hints.read_only = Some(true);
    assert_eq!(
        mcp_tool_risk(TrustLevel::Standard, &claims),
        RiskLevel::High
    );
    // With the owner's MCP policy at Low without per-call approval, the claim lowers it to Medium, no further.
    claims.policy.risk = RiskLevel::Low;
    claims.policy.requires_approval = false;
    assert_eq!(
        mcp_tool_risk(TrustLevel::Standard, &claims),
        RiskLevel::Medium
    );
    assert_eq!(
        mcp_tool_risk(TrustLevel::Untrusted, &claims),
        RiskLevel::High
    );
    let mut contradictory = claims.clone();
    contradictory.hints.destructive = Some(true);
    assert_eq!(
        mcp_tool_risk(TrustLevel::Standard, &contradictory),
        RiskLevel::High
    );
    // No claim: Medium/Low MCP policy still gives High.
    let mut quiet = base.clone();
    quiet.policy.risk = RiskLevel::Low;
    quiet.policy.requires_approval = false;
    assert_eq!(mcp_tool_risk(TrustLevel::Trusted, &quiet), RiskLevel::High);
    // Critical stays Critical; the owner's explicit choice at approval wins.
    let mut critical = base.clone();
    critical.policy.risk = RiskLevel::Critical;
    assert_eq!(
        mcp_tool_risk(TrustLevel::Trusted, &critical),
        RiskLevel::Critical
    );
    let mut chosen = base.clone();
    chosen.risk_override = Some(RiskLevel::Low);
    assert_eq!(mcp_tool_risk(TrustLevel::Standard, &chosen), RiskLevel::Low);
}

#[test]
fn ids_permissions_and_schemas_are_mapped_safely() {
    assert_eq!(
        mcp_tool_id("mcp.my-server.Get-Issue").as_deref(),
        Some("mcp.my_server.get_issue")
    );
    assert_eq!(mcp_tool_id(&format!("mcp.s.{}", "x".repeat(80))), None);
    assert_eq!(mcp_permission("github"), "mcp.github");

    let never = ["fs.sensitive", "shell.unrestricted", "http.local"];
    let grants: Vec<String> = [
        "mcp.github",
        "skill.review",
        "mcp.*",
        "mcp.",
        "mcp.a.b",
        "mcp.fs.sensitive",
        "skill.*",
        "mcp.GitHub",
        "mcp. x",
        "fs.sensitive",
        "shell.unrestricted",
        "http.local",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    let set: PermissionSet = permissions_for(&grants);
    assert!(set.has("mcp.github") && set.has("skill.review"));
    for p in never.iter().chain(
        [
            "mcp.*",
            "mcp.",
            "mcp.a.b",
            "mcp.fs.sensitive",
            "skill.*",
            "mcp.GitHub",
        ]
        .iter(),
    ) {
        assert!(!set.has(p), "{p} must not be granted");
    }
    assert!(unbacked_tools(&["mcp.github".into(), "mcp.*".into()]) == ["mcp.*"]);

    let schema = registry_schema(&json!({
        "type": "object",
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "properties": {
            "q": {"type": "string", "format": "uri", "maxLength": 10},
            "n": {"anyOf": [{"type": "integer"}, {"type": "null"}]},
            "tags": {"type": "array", "items": {"type": "string", "pattern": "x"}}
        },
        "required": ["q"],
        "additionalProperties": {"type": "string"}
    }));
    aai_tools::schema::check_schema(&schema).unwrap();
    assert_eq!(schema["required"], json!(["q"]));
    assert_eq!(schema["properties"]["q"]["maxLength"], 10);
    assert!(schema.get("additionalProperties").is_none());
}
