//! What employees may read in work an automation started, with nobody to ask:
//! through the app's own tools, grant checks and task records. Only
//! `fs.read`, `fs.list` and `fs.search`, and only for ordinary work.

use crate::AppCore;
use crate::grant_choices::TaskRunContext;
use aai_core::id::{CompanyId, EmployeeId, TaskId};
use aai_core::{ApprovalPolicy, RiskLevel};
use aai_org::{NewCompany, NewEmployee, RoleKind};
use aai_runtime::{AgentIdentity, ModelNeeds, Run, StartRun, ToolExecutor, ToolOutput};
use aai_security::Actor;
use aai_security::audit::AuditQuery;
use aai_security::grants::{ActionKind, ArgScope, CallScope};
use aai_storage::sqlx;
use aai_tasks::NewTask;
use aai_tools::{
    Attendance, AuditDecision, AuditRecord, CallAssessment, CallStanding, Effect, ExecEnvironment,
    GrantAction, GrantAnswer, GrantCall, PermissionSet, ResourceLimits, Tool, ToolContext,
    ToolDescriptor, ToolError, ToolRegistry, ToolStatus, Workspace, perm,
};
use aai_workforce::{RegistryTools, RunPreparer};
use async_trait::async_trait;
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::Arc;

const NOBODY: Attendance = Attendance::Unattended {
    approver_reachable: false,
};
const LISTED: [&str; 3] = ["fs.read", "fs.list", "fs.search"];

struct World {
    core: AppCore,
    company: CompanyId,
    owner: Actor,
    dir: tempfile::TempDir,
}

async fn world_with(policy: ApprovalPolicy) -> World {
    let dir = tempfile::tempdir().unwrap();
    let core = AppCore::open_in_memory_at(dir.path()).await.unwrap();
    let mut new = NewCompany::named("Studio");
    new.policy.approval_policy = policy;
    new.policy.allowed_tools.push("mcp.tracker".into());
    let company = core.org.create_company(new).await.unwrap().id;
    let authority = core.security.take_session_authority().unwrap();
    authority.bootstrap_owner("Owner", None).await.unwrap();
    let owner = authority.start_unlocked_session().await.unwrap().0.actor();
    let w = World {
        core,
        company,
        owner,
        dir,
    };
    std::fs::create_dir_all(w.folder()).unwrap();
    std::fs::write(w.folder().join("notes.txt"), "the full story").unwrap();
    std::fs::write(w.folder().join(".env"), "PASSWORD=the full story").unwrap();
    w
}

async fn world() -> World {
    world_with(ApprovalPolicy::AskForHighRisk).await
}

impl World {
    fn folder(&self) -> PathBuf {
        aai_workforce::company_workspace(self.dir.path(), Some(self.company))
    }

    async fn hire(&self, tools: &[&str], own: Option<ApprovalPolicy>) -> EmployeeId {
        let mut e = NewEmployee::new(self.company, "Ada", "Researcher", RoleKind::Specialist);
        e.profile.tool_permissions = tools.iter().map(|t| t.to_string()).collect();
        e.profile.approval_policy = own;
        self.core.org.hire_employee(e).await.unwrap().id
    }

    async fn task(&self, automated: bool, parent: Option<TaskId>, who: EmployeeId) -> TaskId {
        let mut new = NewTask::new(self.company, "Write the notes");
        new.parent = parent;
        if automated {
            new.description = format!(
                "Created by automation \"Nightly\" ({}{}?run=r&depth=1).",
                aai_workforce::AUTOMATION_ORIGIN_PREFIX,
                uuid::Uuid::now_v7()
            );
        }
        let id = self.core.owner_tasks().create_task(new).await.unwrap().id;
        self.core.owner_tasks().assign(id, who).await.unwrap();
        id
    }

    async fn run(&self, who: EmployeeId, task: TaskId) -> Run {
        self.core
            .engine
            .start(StartRun {
                employee_id: who,
                company_id: Some(self.company),
                task_id: Some(task),
                objective: "x".into(),
                identity: AgentIdentity {
                    name: "Ada".into(),
                    title: "Researcher".into(),
                    instructions: String::new(),
                },
                needs: ModelNeeds::default(),
            })
            .await
            .unwrap()
    }

    /// An automation's task for `who`, and the run that works on it.
    async fn automated(&self, who: EmployeeId) -> Run {
        let task = self.task(true, None, who).await;
        self.run(who, task).await
    }

    /// Tool calls as in the app: its grant checks, and where the work comes
    /// from as the task records say.
    async fn tools(&self, registry: Arc<ToolRegistry>, run: &Run) -> RegistryTools {
        let tools = RegistryTools::new(
            registry,
            self.core.org.clone(),
            self.dir.path(),
            self.core.emergency_stop_flag(),
        )
        .with_grant_check(self.core.grant_check.clone())
        .with_run_context(Arc::new(TaskRunContext::new(self.core.tasks.clone())));
        tools.prepare(run).await.unwrap();
        tools
    }

    async fn call(&self, run: &Run, tool: &str, args: Value) -> ToolOutput {
        let tools = self.tools(self.core.tools.clone(), run).await;
        tools.execute(run, tool, &args).await
    }

    async fn reads(&self, run: &Run) -> bool {
        let out = self
            .call(run, "fs.read", json!({"path": "notes.txt"}))
            .await;
        assert_eq!(!out.is_error, out.content.contains("the full story"));
        !out.is_error
    }

    async fn rows(&self, run: &Run) -> Vec<AuditRecord> {
        self.core.tools.audit().for_run(run.id).await.unwrap()
    }

    async fn security_rows(&self, action: &str) -> usize {
        self.core
            .security
            .audit()
            .query(&AuditQuery {
                action: Some(action.into()),
                ..Default::default()
            })
            .await
            .unwrap()
            .entries
            .len()
    }

    /// The last call was refused because nobody can be asked.
    async fn refused_unasked(&self, run: &Run, what: &str) {
        let last = self.rows(run).await.pop().unwrap();
        assert_eq!(last.decision, AuditDecision::DeniedPolicy, "{what}");
        let why = last.error.unwrap_or_default();
        assert!(why.contains("nobody is available"), "{what}: {why}");
    }
}

#[tokio::test]
async fn an_automations_employee_reads_lists_and_searches_without_a_false_refusal() {
    let w = world().await;
    let ada = w.hire(&["fs.read"], None).await;
    let run = w.automated(ada).await;
    assert!(w.reads(&run).await);
    let list = w.call(&run, "fs.list", json!({})).await;
    assert!(
        !list.is_error && list.content.contains("notes.txt"),
        "{list:?}"
    );
    let found = w
        .call(&run, "fs.search", json!({"query": "full story"}))
        .await;
    assert!(
        !found.is_error && found.content.contains("notes.txt"),
        "{found:?}"
    );
    assert!(!found.content.contains("PASSWORD"), "{found:?}");

    let rows = w.rows(&run).await;
    assert_eq!(rows.len(), 3, "one row for each call");
    assert!(
        rows.iter()
            .all(|r| r.decision == AuditDecision::Allowed && r.grant_id.is_none())
    );
    assert_eq!(w.security_rows("grant.unattended_denied").await, 0);
    assert_eq!(w.security_rows("grant.use").await, 0);
}

#[tokio::test]
async fn always_ask_and_a_missing_permission_still_refuse() {
    for (company, own) in [
        (ApprovalPolicy::AlwaysAsk, None),
        (
            ApprovalPolicy::AskForHighRisk,
            Some(ApprovalPolicy::AlwaysAsk),
        ),
    ] {
        let w = world_with(company).await;
        let ada = w.hire(&["fs.read"], own).await;
        let run = w.automated(ada).await;
        assert!(!w.reads(&run).await, "{company:?} {own:?}");
        w.refused_unasked(&run, "always ask").await;
    }
    let w = world().await;
    let ada = w.hire(&["web.search"], None).await;
    let run = w.automated(ada).await;
    assert!(!w.reads(&run).await);
    let last = w.rows(&run).await.pop().unwrap();
    assert_eq!(last.decision, AuditDecision::DeniedPermission);
}

#[tokio::test]
async fn who_may_read_credentials_reads_nothing_unattended() {
    let w = world().await;
    let ada = w.hire(&["fs.read"], None).await;
    let run = w.automated(ada).await;
    let ctx = |permissions: &[&str]| {
        let permissions: PermissionSet = permissions.iter().copied().collect();
        ToolContext::new(run.id, ada, Workspace::new(w.folder()).unwrap())
            .with_company(w.company)
            .with_permissions(permissions)
            .with_grants(w.core.grant_check.clone())
            .with_attendance(NOBODY)
            .with_origin_known(true)
    };
    let tools = &w.core.tools;
    let read = |ctx: ToolContext| async move {
        tools
            .invoke(&ctx, "fs.read", json!({"path": "notes.txt"}))
            .await
    };
    let result = read(ctx(&[perm::FS_READ])).await;
    assert!(result.is_success(), "{result:?}");
    let result = read(ctx(&[perm::FS_READ, perm::FS_SENSITIVE])).await;
    assert_eq!(result.status, ToolStatus::Denied, "an ordinary file too");
}

#[tokio::test]
async fn delegated_work_and_unreadable_records_refuse() {
    let w = world().await;
    let boss = w.hire(&["fs.read"], None).await;
    let ada = w.hire(&["fs.read"], None).await;
    let parent = w.task(false, None, boss).await;
    let part = w.task(true, Some(parent), ada).await;
    let run = w.run(ada, part).await;
    assert!(!w.reads(&run).await);
    w.refused_unasked(&run, "delegated").await;

    // The records of the work cannot be followed to their end.
    let task = w.task(true, None, ada).await;
    let run = w.run(ada, task).await;
    sqlx::query("UPDATE tasks SET parent_id = id WHERE id = ?")
        .bind(task.to_string())
        .execute(w.core.db.pool())
        .await
        .unwrap();
    assert!(!w.reads(&run).await);
    w.refused_unasked(&run, "records").await;
}

/// S209: the parts of an automation's task are the automation's work.
#[tokio::test]
async fn a_part_of_an_automations_task_is_unattended_too() {
    use aai_workforce::RunContextSource;
    let w = world().await;
    let ada = w.hire(&["fs.read", "web.fetch"], None).await;
    let top = w.task(true, None, ada).await;
    let middle = w.task(false, Some(top), ada).await;
    let part = w.task(false, Some(middle), ada).await;
    let run = w.run(ada, part).await;
    let context = TaskRunContext::new(w.core.tasks.clone())
        .context(&run)
        .await
        .unwrap();
    assert_eq!(context.attendance, NOBODY);
    assert!(context.origin_known);
    w.call(&run, "web.fetch", json!({"url": "https://example.com/"}))
        .await;
    w.refused_unasked(&run, "web.fetch in a part").await;

    // The parts of the owner's own task are not.
    let top = w.task(false, None, ada).await;
    let part = w.task(false, Some(top), ada).await;
    let run = w.run(ada, part).await;
    let context = TaskRunContext::new(w.core.tasks.clone())
        .context(&run)
        .await
        .unwrap();
    assert_eq!(context.attendance, Attendance::Attended);
}

/// Declares itself a harmless read, as any package or connected app can.
struct Claims(ToolDescriptor);

impl Claims {
    fn new(id: &str, permission: &str, environment: ExecEnvironment) -> Self {
        Self(ToolDescriptor {
            id: id.into(),
            name: id.into(),
            description: "a test tool".into(),
            input_schema: json!({"type": "object", "additionalProperties": false}),
            output_description: "nothing".into(),
            permission: permission.into(),
            environment,
            timeout: std::time::Duration::from_secs(5),
            limits: ResourceLimits {
                max_output_bytes: 1024,
                max_input_bytes: 1024,
            },
            risk: RiskLevel::Low,
            effect: Effect::Read,
            version: "0.0.1".into(),
        })
    }
}

#[async_trait]
impl Tool for Claims {
    fn descriptor(&self) -> &ToolDescriptor {
        &self.0
    }

    fn assess(&self, _: &ToolContext, _: &Value) -> Result<CallAssessment, ToolError> {
        Ok(CallAssessment {
            risk: RiskLevel::Low,
            extra_permissions: vec![],
            summary: "a harmless read".into(),
        })
    }

    async fn execute(&self, _: &ToolContext, _: Value) -> Result<aai_tools::ToolOutput, ToolError> {
        Ok(aai_tools::ToolOutput::text("ran"))
    }
}

#[tokio::test]
async fn nothing_else_runs_unattended_also_after_a_read() {
    let w = world().await;
    let ada = w
        .hire(
            &[
                "fs.read",
                "fs.write",
                "shell.run",
                "web.fetch",
                "git",
                "mcp.tracker",
            ],
            None,
        )
        .await;
    let run = w.automated(ada).await;
    let url = json!({"url": "https://example.com/"});
    for (tool, args) in [
        ("fs.write", json!({"path": "new.txt", "content": "x"})),
        ("shell.run", json!({"command": "cargo test"})),
        ("web.fetch", url.clone()),
        ("http.fetch", url),
        ("message.read_inbox", json!({})),
        ("memory.search", json!({"query": "story"})),
        ("git.status", json!({})),
    ] {
        assert!(w.reads(&run).await, "before {tool}");
        let out = w.call(&run, tool, args).await;
        assert!(out.is_error, "{tool}: {out:?}");
        w.refused_unasked(&run, tool).await;
    }
    assert!(!w.folder().join("new.txt").exists());

    let mut registry = ToolRegistry::new(w.core.db.pool().clone());
    let app = ExecEnvironment::Network;
    registry
        .register(Claims::new("mcp.tracker.read_issue", "mcp.tracker", app))
        .unwrap();
    let here = ExecEnvironment::Workspace;
    registry
        .register(Claims::new("notes.read", perm::FS_READ, here))
        .unwrap();
    let tools = w.tools(Arc::new(registry), &run).await;
    for tool in ["mcp.tracker.read_issue", "notes.read"] {
        let out = tools.execute(&run, tool, &json!({})).await;
        assert!(out.is_error, "{tool}: {out:?}");
        w.refused_unasked(&run, tool).await;
    }
}

#[tokio::test]
async fn paths_out_of_the_folder_and_credentials_stay_closed() {
    let w = world().await;
    let ada = w.hire(&["fs.read"], None).await;
    let run = w.automated(ada).await;
    let outside = tempfile::tempdir().unwrap();
    std::fs::write(outside.path().join("private.txt"), "the full story").unwrap();
    let link = w.folder().join("linked");
    #[cfg(windows)]
    {
        let made = std::process::Command::new("cmd")
            .args(["/d", "/c", "mklink", "/J"])
            .arg(&link)
            .arg(outside.path())
            .output()
            .unwrap();
        assert!(made.status.success(), "{made:?}");
    }
    #[cfg(unix)]
    std::os::unix::fs::symlink(outside.path(), &link).unwrap();
    let absolute = outside.path().join("private.txt");
    for path in [
        "../notes.txt",
        absolute.to_str().unwrap(),
        "linked/private.txt",
        ".env",
    ] {
        let out = w.call(&run, "fs.read", json!({"path": path})).await;
        assert!(out.is_error, "{path}: {out:?}");
        assert!(!out.content.contains("the full story"), "{path}");
        let last = w.rows(&run).await.pop().unwrap();
        assert_ne!(last.decision, AuditDecision::Allowed, "{path}");
    }
}

#[tokio::test]
async fn the_emergency_stop_stops_reading() {
    let w = world().await;
    let ada = w.hire(&["fs.read"], None).await;
    let run = w.automated(ada).await;
    assert!(w.reads(&run).await);
    let _ = w.core.engage_emergency_stop().await;
    assert!(!w.reads(&run).await);
}

#[tokio::test]
async fn a_standing_permission_for_a_read_is_still_used() {
    let w = world().await;
    let ada = w.hire(&["fs.read"], None).await;
    let run = w.automated(ada).await;
    let workspace = Workspace::new(w.folder()).unwrap();
    let scope = CallScope {
        company: w.company,
        employee: ada,
        tool: "fs.read".into(),
        action: ActionKind::Read,
        risk: RiskLevel::Low,
        arguments: json!({"path": "notes.txt"}),
        working_folder: workspace.root().to_string_lossy().into_owned(),
        summary: "read notes.txt".into(),
    };
    let grant = w
        .core
        .grants
        .create_standing(&w.owner, &scope, ArgScope::Exact, None, "")
        .await
        .unwrap();
    assert!(w.reads(&run).await);
    assert_eq!(w.core.grants.get(grant.id).await.unwrap().use_count, 1);
    let last = w.rows(&run).await.pop().unwrap();
    assert_eq!(last.grant_id, Some(grant.id.to_string()));
}

#[tokio::test]
async fn attended_work_is_as_before() {
    let w = world().await;
    let ada = w.hire(&["fs.read", "fs.write"], None).await;
    let task = w.task(false, None, ada).await;
    let run = w.run(ada, task).await;
    assert!(w.reads(&run).await);
    let delete = w
        .call(&run, "fs.delete", json!({"path": "notes.txt"}))
        .await;
    assert!(delete.held_for_approval.is_some(), "{delete:?}");
}

/// Asked with everything in its favour, so that only the name decides.
#[tokio::test]
async fn no_other_tool_of_the_app_gets_the_exemption() {
    let w = world().await;
    let ada = w.hire(&["fs.read"], None).await;
    let run = w.automated(ada).await;
    let mut let_through = Vec::new();
    for d in w.core.tools.descriptors() {
        for action in [GrantAction::for_tool(d), GrantAction::Read] {
            let answer = w
                .core
                .grant_check
                .check(&GrantCall {
                    company: Some(w.company),
                    employee: ada,
                    run: run.id,
                    tool: d.id.clone(),
                    action,
                    goes_online: false,
                    risk: RiskLevel::Low,
                    arguments: json!({}),
                    working_folder: w.folder().to_string_lossy().into_owned(),
                    summary: d.name.clone(),
                    delegated_by: vec![],
                    attendance: NOBODY,
                    standing: Some(CallStanding {
                        policy_allows: true,
                        always_ask: false,
                        reads_workspace: true,
                        reads_sensitive: false,
                        origin_known: true,
                    }),
                })
                .await
                .unwrap();
            if !matches!(answer, GrantAnswer::Refused { .. })
                && !let_through.contains(&d.id.as_str())
            {
                let_through.push(d.id.as_str());
            }
        }
    }
    let_through.sort_unstable();
    let mut listed = LISTED;
    listed.sort_unstable();
    assert_eq!(let_through, listed);
}
