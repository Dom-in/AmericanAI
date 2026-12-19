//! Shared fixture for the MCP tool tests: an in-process MCP server on a
//! loopback port and the application around it.

#![allow(dead_code, unused_imports)]

pub use aai_core::{ApprovalPolicy, EventBus, RiskLevel};
pub use aai_gateway::*;
pub use aai_mcp::{
    AccessScope, CallOutcome, HttpConfig, McpConfig, McpManager, McpServer, McpTransport,
    MemorySecrets, NewMcpServer, ToolPolicyPatch, TrustLevel, WorkforceState,
};
pub use aai_org::{CompanyPatch, NewCompany, NewEmployee, OrgService, RoleKind};
pub use aai_router::Router as ModelRouter;
pub use aai_runtime::{AgentStatus, Engine, EngineConfig, Run};
pub use aai_storage::Db;
pub use aai_tasks::{NewTask, TaskService, TaskStatus};
pub use aai_tools::{
    ApprovalStatus, AuditDecision, PermissionSet, ToolContext, ToolRegistry, ToolStatus, Workspace,
};
pub use aai_workforce::*;
pub use axum::extract::State;
pub use axum::http::header;
pub use axum::response::{IntoResponse, Response};
pub use axum::routing::post;
pub use serde_json::{Value, json};
pub use std::collections::BTreeMap;
pub use std::sync::atomic::{AtomicBool, Ordering};
pub use std::sync::{Arc, Mutex};
pub use std::time::{Duration, Instant};

// ----- an in-process MCP server (revision 2026-07-28, stateless HTTP) -----------

pub struct FakeServer {
    pub tools: Mutex<Vec<Value>>,
    pub calls: Mutex<Vec<String>>,
}

pub fn base_tools() -> Vec<Value> {
    vec![
        json!({"name": "echo", "description": "Echo the text back.", "inputSchema": {
            "type": "object", "properties": {"text": {"type": "string", "pattern": "^.*$"}}, "required": ["text"]}}),
        json!({"name": "slow", "description": "Sleep, then answer.", "inputSchema": {
            "type": "object", "properties": {"ms": {"type": "integer"}}}}),
    ]
}

pub fn json_result(id: &Value, result: Value) -> Response {
    (
        [(header::CONTENT_TYPE, "application/json")],
        json!({"jsonrpc": "2.0", "id": id, "result": result}).to_string(),
    )
        .into_response()
}

pub async fn handle(State(server): State<Arc<FakeServer>>, body: String) -> Response {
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

pub async fn serve() -> (Arc<FakeServer>, String) {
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

pub struct World {
    pub db: Db,
    pub org: OrgService,
    pub tasks: TaskService,
    pub gateway: Gateway,
    pub router: ModelRouter,
    pub bus: EventBus,
    pub mcp: McpManager,
    pub fake: Arc<FakeServer>,
    pub server: McpServer,
    pub company: aai_core::id::CompanyId,
    pub dir: tempfile::TempDir,
    pub stop: Arc<AtomicBool>,
}

pub fn mcp_config() -> McpConfig {
    McpConfig {
        request_timeout: Duration::from_secs(10),
        call_timeout: Duration::from_secs(20),
        ..McpConfig::default()
    }
}

pub async fn world_with(config: McpConfig) -> World {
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

pub async fn world() -> World {
    world_with(mcp_config()).await
}

impl World {
    pub async fn approve_for_employees(&self, overrides: BTreeMap<String, RiskLevel>) {
        let view = self.mcp.workforce_server(self.server.id).await.unwrap();
        self.mcp
            .approve_for_workforce(self.server.id, &view.tool_list_hash, overrides, "owner")
            .await
            .unwrap();
    }

    /// The owner's MCP policy for every tool: `requires_approval` as given.
    pub async fn per_call_approval(&self, required: bool) {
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

    pub async fn registry(&self) -> (Arc<ToolRegistry>, McpToolset, McpRegistration) {
        let mut registry = ToolRegistry::new(self.db.pool().clone()).with_events(self.bus.clone());
        let toolset = McpToolset::new(self.mcp.clone());
        let report = toolset.register(&mut registry).await.unwrap();
        (Arc::new(registry), toolset, report)
    }

    pub async fn employee(&self, tools: &[&str]) -> aai_core::id::EmployeeId {
        let mut e = NewEmployee::new(self.company, "Ada", "Developer", RoleKind::Specialist);
        e.profile.tool_permissions = tools.iter().map(|t| t.to_string()).collect();
        self.org.hire_employee(e).await.unwrap().id
    }

    pub async fn set_policy(&self, approval_policy: ApprovalPolicy) {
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
    pub async fn ctx(&self, employee: aai_core::id::EmployeeId) -> ToolContext {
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
    pub async fn dispatcher(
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

    pub async fn task_for(&self, who: aai_core::id::EmployeeId) -> aai_core::id::TaskId {
        let mut new = NewTask::new(self.company, "Use the external tool");
        new.status = Some(TaskStatus::Ready);
        let t = self.tasks.create_task(new).await.unwrap();
        self.tasks.assign(t.id, who).await.unwrap();
        t.id
    }
}

pub fn call(name: &str, args: Value) -> MockStep {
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

pub fn offered(mock: &MockProvider, n: usize) -> Vec<String> {
    mock.requests()[n]
        .tools
        .iter()
        .map(|t| t.name.clone())
        .collect()
}

pub fn tool_results(mock: &MockProvider, n: usize) -> String {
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
