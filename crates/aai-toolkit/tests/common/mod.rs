//! Shared fixture: an in-memory database with two companies, an org chart,
//! a project and tasks, the real services, and a registry holding the toolkit.
#![allow(dead_code)]

use aai_browser::BrowserService;
use aai_comms::{CommsConfig, CommsResult, CommsService, Directory, GuardConfig};
use aai_core::id::{CompanyId, DepartmentId, EmployeeId, ProjectId, RunId, TaskId};
use aai_core::{ApprovalPolicy, EventBus};
use aai_memory::MemoryService;
use aai_memory::knowledge::KnowledgeBase;
use aai_storage::Db;
use aai_tasks::{NewProject, NewTask, TaskService};
use aai_toolkit::{GitTools, ToolkitServices, register_toolkit};
use aai_tools::{PermissionSet, ToolContext, ToolRegistry, ToolResult, ToolStatus, Workspace};
use async_trait::async_trait;
use serde_json::Value;
use sqlx::{Row, SqlitePool};
use std::path::Path;

/// The organisation directory comms needs, answered from the employees table.
pub struct SqlDirectory {
    pub pool: SqlitePool,
    pub announcers: Vec<EmployeeId>,
}

#[async_trait]
impl Directory for SqlDirectory {
    async fn manager_of(&self, employee: EmployeeId) -> CommsResult<Option<EmployeeId>> {
        let row = sqlx::query("SELECT manager_id FROM employees WHERE id = ?")
            .bind(employee.to_string())
            .fetch_optional(&self.pool)
            .await?;
        Ok(row
            .and_then(|r| r.get::<Option<String>, _>("manager_id"))
            .and_then(|m| m.parse().ok()))
    }

    async fn can_announce(&self, employee: EmployeeId, _company: CompanyId) -> CommsResult<bool> {
        Ok(self.announcers.contains(&employee))
    }

    async fn department_members(&self, _department: DepartmentId) -> CommsResult<Vec<EmployeeId>> {
        Ok(Vec::new())
    }

    async fn display_name(&self, employee: EmployeeId) -> CommsResult<Option<String>> {
        let row = sqlx::query("SELECT name FROM employees WHERE id = ?")
            .bind(employee.to_string())
            .fetch_optional(&self.pool)
            .await?;
        Ok(row.map(|r| r.get("name")))
    }
}

/// Optional services a test adds on top of tasks, comms and memory.
#[derive(Default)]
pub struct Extra {
    pub git: Option<GitTools>,
    pub browser: Option<BrowserService>,
    pub guard: Option<GuardConfig>,
}

pub struct Fx {
    pub db: Db,
    pub registry: ToolRegistry,
    pub registered: Vec<String>,
    pub tasks: TaskService,
    pub comms: CommsService,
    pub memory: MemoryService,
    pub knowledge: KnowledgeBase,
    pub git: Option<GitTools>,
    pub browser: Option<BrowserService>,
    pub dir: tempfile::TempDir,
    pub workspace: Workspace,
    pub company: CompanyId,
    pub other_company: CompanyId,
    pub department: DepartmentId,
    /// Alice's and Bob's manager.
    pub manager: EmployeeId,
    /// Works on `task`.
    pub alice: EmployeeId,
    /// Same department as Alice; owns `bob_task`.
    pub bob: EmployeeId,
    /// No manager and no department.
    pub loner: EmployeeId,
    /// Employee of the other company.
    pub mallory: EmployeeId,
    pub project: ProjectId,
    pub task: TaskId,
    pub bob_task: TaskId,
    /// A task of the other company, with a recognisable title.
    pub foreign_task: TaskId,
}

pub const FOREIGN_TITLE: &str = "Top secret merger plan of the other company";

async fn add_company(db: &Db, name: &str) -> CompanyId {
    let id = CompanyId::new();
    sqlx::query("INSERT INTO companies (id, name, created_at, updated_at) VALUES (?, ?, '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')")
        .bind(id.to_string())
        .bind(name)
        .execute(db.pool())
        .await
        .unwrap();
    id
}

async fn add_department(db: &Db, company: CompanyId, name: &str) -> DepartmentId {
    let id = DepartmentId::new();
    sqlx::query("INSERT INTO departments (id, company_id, name, created_at) VALUES (?, ?, ?, '2026-01-01T00:00:00Z')")
        .bind(id.to_string())
        .bind(company.to_string())
        .bind(name)
        .execute(db.pool())
        .await
        .unwrap();
    id
}

async fn add_employee(
    db: &Db,
    company: CompanyId,
    name: &str,
    department: Option<DepartmentId>,
    manager: Option<EmployeeId>,
) -> EmployeeId {
    let id = EmployeeId::new();
    sqlx::query(
        "INSERT INTO employees (id, company_id, department_id, manager_id, name, title, role_kind, status, created_at)
         VALUES (?, ?, ?, ?, ?, 'Engineer', 'specialist', 'active', '2026-01-01T00:00:00Z')",
    )
    .bind(id.to_string())
    .bind(company.to_string())
    .bind(department.map(|d| d.to_string()))
    .bind(manager.map(|m| m.to_string()))
    .bind(name)
    .execute(db.pool())
    .await
    .unwrap();
    id
}

impl Fx {
    pub async fn new() -> Self {
        Self::with(|_, _| Extra::default()).await
    }

    /// `extra` receives the database and the workspace root and returns the
    /// optional services to register as well.
    pub async fn with(extra: impl FnOnce(&Db, &Path) -> Extra) -> Self {
        let db = Db::open_in_memory().await.unwrap();
        let dir = tempfile::tempdir().unwrap();
        let workspace = Workspace::new(dir.path()).unwrap();
        let company = add_company(&db, "Acme").await;
        let other_company = add_company(&db, "Globex").await;
        let department = add_department(&db, company, "Engineering").await;
        let manager = add_employee(&db, company, "Grace Manager", Some(department), None).await;
        let alice =
            add_employee(&db, company, "Alice Smith", Some(department), Some(manager)).await;
        let bob = add_employee(&db, company, "Bob Jones", Some(department), Some(manager)).await;
        let loner = add_employee(&db, company, "Lone Ranger", None, None).await;
        let mallory = add_employee(&db, other_company, "Mallory", None, None).await;

        let bus = EventBus::new(1024);
        let tasks = TaskService::new(db.clone(), bus.clone());
        let project = tasks
            .create_project(NewProject::new(company, "Widgets"))
            .await
            .unwrap();
        let mut t = NewTask::new(company, "Build the widget importer");
        t.project = Some(project.id);
        t.assignee = Some(alice);
        t.department = Some(department);
        t.description = "Import widgets from CSV files.".into();
        t.spec.acceptance_criteria = vec![
            "CSV files with headers are imported".into(),
            "Malformed rows are reported".into(),
        ];
        let task = tasks.create_task(t).await.unwrap().id;
        let mut b = NewTask::new(company, "Write the exporter");
        b.project = Some(project.id);
        b.assignee = Some(bob);
        b.department = Some(department);
        let bob_task = tasks.create_task(b).await.unwrap().id;
        let foreign_project = tasks
            .create_project(NewProject::new(other_company, "Merger"))
            .await
            .unwrap();
        let mut f = NewTask::new(other_company, FOREIGN_TITLE);
        f.project = Some(foreign_project.id);
        f.assignee = Some(mallory);
        let foreign_task = tasks.create_task(f).await.unwrap().id;

        let extra = extra(&db, dir.path());
        let directory = std::sync::Arc::new(SqlDirectory {
            pool: db.pool().clone(),
            announcers: vec![manager],
        });
        let comms = CommsService::builder(db.clone(), bus.clone(), directory)
            .config(CommsConfig {
                guard: extra.guard.unwrap_or(GuardConfig::DISABLED),
                ..CommsConfig::default()
            })
            .build();
        let memory = MemoryService::new(&db);
        let knowledge = KnowledgeBase::new(&db);

        let mut registry = ToolRegistry::new(db.pool().clone());
        let registered = register_toolkit(
            &mut registry,
            ToolkitServices {
                db: db.clone(),
                git: extra.git.clone(),
                browser: extra.browser.clone(),
                memory: Some(memory.clone()),
                knowledge: Some(knowledge.clone()),
                tasks: Some(tasks.clone()),
                comms: Some(comms.clone()),
                test_runs: None,
            },
        )
        .expect("every toolkit descriptor registers");

        Self {
            db,
            registry,
            registered,
            tasks,
            comms,
            memory,
            knowledge,
            git: extra.git,
            browser: extra.browser,
            dir,
            workspace,
            company,
            other_company,
            department,
            manager,
            alice,
            bob,
            loner,
            mallory,
            project: project.id,
            task,
            bob_task,
            foreign_task,
        }
    }

    /// A context in the fixture company with a permissive policy (so tests
    /// about behaviour are not held for approval).
    pub fn ctx(&self, employee: EmployeeId, task: Option<TaskId>, perms: &[&str]) -> ToolContext {
        let permissions: PermissionSet = perms.iter().copied().collect();
        let mut ctx = ToolContext::new(RunId::new(), employee, self.workspace.clone())
            .with_company(self.company)
            .with_permissions(permissions)
            .with_policy(ApprovalPolicy::AllowWithinLimits);
        if let Some(t) = task {
            ctx = ctx.with_task(t);
        }
        ctx
    }

    /// Alice working on her task.
    pub fn alice(&self, perms: &[&str]) -> ToolContext {
        self.ctx(self.alice, Some(self.task), perms)
    }

    pub async fn call(&self, ctx: &ToolContext, tool: &str, args: Value) -> ToolResult {
        self.registry.invoke(ctx, tool, args).await
    }
}

/// The result, asserting it succeeded.
#[track_caller]
pub fn ok(r: &ToolResult) -> &ToolResult {
    assert_eq!(
        r.status,
        ToolStatus::Success,
        "expected success from {}, got: {}",
        r.tool,
        r.render_for_model()
    );
    r
}

/// The error code, asserting the call did not succeed.
#[track_caller]
pub fn code(r: &ToolResult) -> String {
    assert!(
        matches!(r.status, ToolStatus::Error | ToolStatus::Denied),
        "expected a failure from {}, got {:?}: {}",
        r.tool,
        r.status,
        r.content
    );
    r.error.as_ref().map(|e| e.code.clone()).unwrap_or_default()
}

pub fn message(r: &ToolResult) -> String {
    r.error
        .as_ref()
        .map(|e| e.message.clone())
        .unwrap_or_default()
}
