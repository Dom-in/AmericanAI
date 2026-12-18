//! Shared fixtures: a scripted model, a fake company and a recording sink.

#![allow(dead_code)]

use aai_core::id::{CompanyId, EmployeeId, ProjectId, TaskId};
use aai_core::{CoreError, CoreResult, EventBus};
use aai_gateway::types::{
    ChatRequest, ChatResponse, ContentPart, Message, Role, StopReason, Usage,
};
use aai_planner::{
    CompanyProfile, CompanySnapshot, CompanyView, ContextDocument, ExistingProject, MemberSkill,
    MilestoneDraft, NewSession, Origin, OwnerRole, Plan, PlanSink, PlannerActor, PlannerConfig,
    PlannerModel, PlannerService, ProjectDraft, RosterMember, TaskDraft,
};
use aai_storage::Db;
use async_trait::async_trait;
use serde_json::{Value, json};
use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};

// ---------------------------------------------------------------------------
// Scripted model
// ---------------------------------------------------------------------------

/// Answers with the queued responses, in order, and records every request.
#[derive(Default)]
pub struct ScriptedModel {
    script: Mutex<VecDeque<CoreResult<ChatResponse>>>,
    pub requests: Mutex<Vec<ChatRequest>>,
}

impl ScriptedModel {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    pub fn push(&self, response: ChatResponse) {
        self.script.lock().unwrap().push_back(Ok(response));
    }

    pub fn push_error(&self, error: CoreError) {
        self.script.lock().unwrap().push_back(Err(error));
    }

    /// Queue a tool call submitting `arguments` through `tool`.
    pub fn push_call(&self, tool: &str, arguments: Value) {
        self.push(tool_response(tool, arguments));
    }

    pub fn calls(&self) -> usize {
        self.requests.lock().unwrap().len()
    }

    pub fn request(&self, index: usize) -> ChatRequest {
        self.requests.lock().unwrap()[index].clone()
    }

    pub fn remaining(&self) -> usize {
        self.script.lock().unwrap().len()
    }
}

#[async_trait]
impl PlannerModel for ScriptedModel {
    async fn complete(&self, request: ChatRequest) -> CoreResult<ChatResponse> {
        self.requests.lock().unwrap().push(request);
        self.script.lock().unwrap().pop_front().unwrap_or_else(|| {
            Err(CoreError::Provider(
                "the script has no more responses".into(),
            ))
        })
    }
}

pub fn tool_response(tool: &str, arguments: Value) -> ChatResponse {
    ChatResponse {
        model: "scripted-1".into(),
        message: Message {
            role: Role::Assistant,
            content: vec![ContentPart::ToolCall {
                id: "call-1".into(),
                name: tool.into(),
                arguments,
            }],
        },
        stop_reason: StopReason::ToolUse,
        usage: Usage::default(),
    }
}

pub fn text_response(text: &str) -> ChatResponse {
    ChatResponse {
        model: "scripted-1".into(),
        message: Message::assistant(text),
        stop_reason: StopReason::EndTurn,
        usage: Usage::default(),
    }
}

/// The text of every part of a request's first user message.
pub fn user_text(request: &ChatRequest) -> String {
    request.messages[0].text()
}

// ---------------------------------------------------------------------------
// Fake company
// ---------------------------------------------------------------------------

pub struct Team {
    pub company: CompanyId,
    pub ada: EmployeeId,
    pub bob: EmployeeId,
    pub cy: EmployeeId,
    pub dan: EmployeeId,
}

pub const DEV_TOOLS: &[&str] = &["fs.read", "fs.write", "git", "build.run", "tests.run"];

fn member(
    id: EmployeeId,
    name: &str,
    title: &str,
    role: OwnerRole,
    skills: &[(&str, u8)],
    tools: &[&str],
) -> RosterMember {
    RosterMember {
        id,
        name: name.into(),
        title: title.into(),
        role,
        department: Some("Engineering".into()),
        manager: None,
        employed: true,
        status: "available".into(),
        skills: skills
            .iter()
            .map(|(n, l)| MemberSkill {
                name: (*n).into(),
                level: *l,
            })
            .collect(),
        tools: tools.iter().map(|t| (*t).to_string()).collect(),
        open_tasks: 0,
    }
}

pub fn team() -> (Team, CompanySnapshot) {
    let t = Team {
        company: CompanyId::new(),
        ada: EmployeeId::new(),
        bob: EmployeeId::new(),
        cy: EmployeeId::new(),
        dan: EmployeeId::new(),
    };
    let mut dan = member(
        t.dan,
        "Dan",
        "Former Engineer",
        OwnerRole::Specialist,
        &[("rust", 5)],
        DEV_TOOLS,
    );
    dan.employed = false;
    dan.status = "retired".into();
    let snapshot = CompanySnapshot {
        profile: CompanyProfile {
            id: t.company,
            name: "Acme Notes".into(),
            mission: "Ship small, reliable desktop apps".into(),
            description: "A three-person software studio".into(),
            allowed_tools: None,
        },
        roster: vec![
            member(
                t.ada,
                "Ada",
                "CEO",
                OwnerRole::Ceo,
                &[("planning", 5)],
                &["task.manage"],
            ),
            member(
                t.bob,
                "Bob",
                "Rust Engineer",
                OwnerRole::Specialist,
                &[("rust", 4), ("windows ui", 3)],
                DEV_TOOLS,
            ),
            member(
                t.cy,
                "Cy",
                "QA Engineer",
                OwnerRole::Specialist,
                &[("testing", 4)],
                &["fs.read", "tests.run"],
            ),
            dan,
        ],
        projects: vec![ExistingProject {
            id: ProjectId::new(),
            name: "Company website".into(),
            status: "active".into(),
            summary: "Marketing site".into(),
            open_tasks: 2,
        }],
        documents: Vec::new(),
    };
    (t, snapshot)
}

#[derive(Default)]
pub struct FakeView {
    pub snapshot: Mutex<Option<CompanySnapshot>>,
}

impl FakeView {
    pub fn new(snapshot: CompanySnapshot) -> Arc<Self> {
        Arc::new(Self {
            snapshot: Mutex::new(Some(snapshot)),
        })
    }

    pub fn update(&self, change: impl FnOnce(&mut CompanySnapshot)) {
        change(self.snapshot.lock().unwrap().as_mut().unwrap());
    }

    fn get(&self, company: CompanyId) -> Option<CompanySnapshot> {
        self.snapshot
            .lock()
            .unwrap()
            .clone()
            .filter(|s| s.profile.id == company)
    }
}

#[async_trait]
impl CompanyView for FakeView {
    async fn company_profile(&self, company: CompanyId) -> CoreResult<Option<CompanyProfile>> {
        Ok(self.get(company).map(|s| s.profile))
    }
    async fn roster(&self, company: CompanyId) -> CoreResult<Vec<RosterMember>> {
        Ok(self.get(company).map(|s| s.roster).unwrap_or_default())
    }
    async fn existing_projects(&self, company: CompanyId) -> CoreResult<Vec<ExistingProject>> {
        Ok(self.get(company).map(|s| s.projects).unwrap_or_default())
    }
    async fn context_documents(
        &self,
        company: CompanyId,
        _objective: &str,
    ) -> CoreResult<Vec<ContextDocument>> {
        Ok(self.get(company).map(|s| s.documents).unwrap_or_default())
    }
}

// ---------------------------------------------------------------------------
// Recording sink
// ---------------------------------------------------------------------------

#[derive(Default)]
pub struct SinkState {
    pub projects: Vec<(ProjectId, ProjectDraft)>,
    pub milestones: Vec<(String, MilestoneDraft)>,
    pub tasks: Vec<(TaskId, TaskDraft)>,
    /// Origin uri -> id of what was created for it.
    pub by_origin: HashMap<String, String>,
    /// Every call, in order, as a short label.
    pub log: Vec<String>,
    /// Fail the n-th `create_task` call (1-based) before creating anything.
    pub fail_task_create: Option<usize>,
    /// On the n-th `create_task` call, create the task and then report failure.
    pub lose_task_ack: Option<usize>,
    /// Fail the next call of the step with this label, once.
    pub fail_step: Option<String>,
    pub task_creates: usize,
    /// Tasks that exist outside anything the planner created (for replans).
    pub known_tasks: Vec<TaskId>,
}

#[derive(Default)]
pub struct FakeSink {
    pub state: Mutex<SinkState>,
}

impl FakeSink {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    pub fn log(&self) -> Vec<String> {
        self.state.lock().unwrap().log.clone()
    }

    pub fn task_titles(&self) -> Vec<String> {
        self.state
            .lock()
            .unwrap()
            .tasks
            .iter()
            .map(|(_, d)| d.title.clone())
            .collect()
    }

    pub fn task(&self, title: &str) -> (TaskId, TaskDraft) {
        self.state
            .lock()
            .unwrap()
            .tasks
            .iter()
            .find(|(_, d)| d.title == title)
            .cloned()
            .unwrap_or_else(|| panic!("no task titled {title:?}"))
    }

    pub fn counts(&self) -> (usize, usize, usize) {
        let s = self.state.lock().unwrap();
        (s.projects.len(), s.milestones.len(), s.tasks.len())
    }

    fn step(&self, label: String) -> CoreResult<()> {
        let mut s = self.state.lock().unwrap();
        if s.fail_step.as_deref() == Some(label.split(' ').next().unwrap_or_default()) {
            s.fail_step = None;
            return Err(CoreError::Internal(format!("simulated failure in {label}")));
        }
        s.log.push(label);
        Ok(())
    }
}

#[async_trait]
impl PlanSink for FakeSink {
    async fn find_project(&self, origin: &Origin) -> CoreResult<Option<ProjectId>> {
        let s = self.state.lock().unwrap();
        Ok(s.by_origin.get(&origin.uri()).map(|id| id.parse().unwrap()))
    }

    async fn create_project(&self, draft: &ProjectDraft) -> CoreResult<ProjectId> {
        let mut s = self.state.lock().unwrap();
        let id = ProjectId::new();
        s.by_origin.insert(draft.origin.uri(), id.to_string());
        s.projects.push((id, draft.clone()));
        s.log.push(format!("create_project {}", draft.name));
        Ok(id)
    }

    async fn find_milestone(&self, origin: &Origin) -> CoreResult<Option<String>> {
        Ok(self
            .state
            .lock()
            .unwrap()
            .by_origin
            .get(&origin.uri())
            .cloned())
    }

    async fn create_milestone(&self, draft: &MilestoneDraft) -> CoreResult<String> {
        let mut s = self.state.lock().unwrap();
        let id = format!("ms-{}", s.milestones.len() + 1);
        s.by_origin.insert(draft.origin.uri(), id.clone());
        s.milestones.push((id.clone(), draft.clone()));
        s.log.push(format!("create_milestone {}", draft.name));
        Ok(id)
    }

    async fn find_task(&self, origin: &Origin) -> CoreResult<Option<TaskId>> {
        let s = self.state.lock().unwrap();
        Ok(s.by_origin.get(&origin.uri()).map(|id| id.parse().unwrap()))
    }

    async fn create_task(&self, draft: &TaskDraft) -> CoreResult<TaskId> {
        let mut s = self.state.lock().unwrap();
        s.task_creates += 1;
        let n = s.task_creates;
        if s.fail_task_create == Some(n) {
            s.fail_task_create = None;
            return Err(CoreError::Internal(
                "simulated crash before creating the task".into(),
            ));
        }
        // A dependency must already exist: the planner creates prerequisites first.
        for d in &draft.dependencies {
            assert!(
                s.tasks.iter().any(|(id, _)| id == d) || s.known_tasks.contains(d),
                "dependency {d} of {} does not exist",
                draft.title
            );
        }
        let id = TaskId::new();
        s.by_origin.insert(draft.origin.uri(), id.to_string());
        s.tasks.push((id, draft.clone()));
        s.log.push(format!("create_task {}", draft.title));
        if s.lose_task_ack == Some(n) {
            s.lose_task_ack = None;
            return Err(CoreError::Internal(
                "simulated crash after creating the task".into(),
            ));
        }
        Ok(id)
    }

    async fn release_plan(&self, _project: ProjectId, tasks: &[TaskId]) -> CoreResult<()> {
        self.step(format!("release_plan {}", tasks.len()))
    }

    async fn add_dependency(&self, task: TaskId, depends_on: TaskId) -> CoreResult<()> {
        self.step(format!("add_dependency {task} {depends_on}"))
    }

    async fn remove_dependency(&self, task: TaskId, depends_on: TaskId) -> CoreResult<()> {
        self.step(format!("remove_dependency {task} {depends_on}"))
    }

    async fn assign_task(&self, task: TaskId, employee: EmployeeId) -> CoreResult<()> {
        self.step(format!("assign_task {task} {employee}"))
    }

    async fn requeue_task(&self, task: TaskId, _reason: &str) -> CoreResult<()> {
        self.step(format!("requeue_task {task}"))
    }

    async fn supersede_task(&self, task: TaskId, replacements: &[TaskId]) -> CoreResult<()> {
        self.step(format!("supersede_task {task} {}", replacements.len()))
    }

    async fn escalate_to_owner(
        &self,
        task: TaskId,
        question: &str,
        _options: &[String],
    ) -> CoreResult<()> {
        self.step(format!("escalate_to_owner {task} {question}"))
    }
}

// ---------------------------------------------------------------------------
// Harness
// ---------------------------------------------------------------------------

pub struct Harness {
    pub db: Db,
    pub bus: EventBus,
    pub team: Team,
    pub model: Arc<ScriptedModel>,
    pub view: Arc<FakeView>,
    pub sink: Arc<FakeSink>,
    pub service: PlannerService,
}

pub async fn insert_company(db: &Db, company: CompanyId) {
    aai_storage::sqlx::query("INSERT INTO companies (id, name, created_at, updated_at) VALUES (?, 'Acme Notes', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')")
        .bind(company.to_string())
        .execute(db.pool())
        .await
        .unwrap();
}

pub async fn harness() -> Harness {
    harness_with(PlannerConfig::default()).await
}

/// A harness whose critique pass is off, for tests about something else.
pub async fn quiet_harness() -> Harness {
    harness_with(PlannerConfig {
        critique: false,
        ..PlannerConfig::default()
    })
    .await
}

pub async fn harness_with(config: PlannerConfig) -> Harness {
    let db = Db::open_in_memory().await.unwrap();
    let (team, snapshot) = team();
    insert_company(&db, team.company).await;
    let bus = EventBus::new(64);
    let model = ScriptedModel::new();
    let view = FakeView::new(snapshot);
    let sink = FakeSink::new();
    let service = PlannerService::new(db.clone(), bus.clone(), config)
        .with_model(model.clone())
        .with_company_view(view.clone())
        .with_sink(sink.clone());
    Harness {
        db,
        bus,
        team,
        model,
        view,
        sink,
        service,
    }
}

impl Harness {
    pub fn snapshot(&self) -> CompanySnapshot {
        self.view.snapshot.lock().unwrap().clone().unwrap()
    }

    pub fn new_session(&self, objective: &str) -> NewSession {
        NewSession {
            company: self.team.company,
            requested_by: owner(),
            objective: objective.into(),
            context: Vec::new(),
        }
    }
}

pub fn owner() -> PlannerActor {
    PlannerActor::owner("dominik")
}

pub const OBJECTIVE: &str = "Build a Windows note-taking app with sync";

// ---------------------------------------------------------------------------
// Scripted outputs
// ---------------------------------------------------------------------------

pub fn task_json(key: &str, title: &str, milestone: &str, depends_on: &[&str]) -> Value {
    json!({
        "key": key,
        "title": title,
        "description": format!("{title}, as described in the project summary."),
        "kind": "feature",
        "acceptance_criteria": [format!("cargo test -p notes --test {key} exits with code 0")],
        "required_skills": ["rust"],
        "required_tools": ["fs.write", "build.run"],
        "priority": "normal",
        "estimate": null,
        "depends_on": depends_on,
        "milestone": milestone,
        "suggested_owner": {"employee_id": null, "role": "specialist", "skills": ["rust"], "reason": "Rust work"},
        "needs_human_approval": false,
        "approval_reason": null
    })
}

/// A plan that passes every rule for the default team: two milestones, three tasks.
pub fn plan_json(team: &Team) -> Value {
    let mut editor = task_json("editor", "Build the note editor", "local", &[]);
    editor["suggested_owner"] =
        json!({"employee_id": team.bob, "role": null, "skills": [], "reason": "Owns the UI"});
    editor["acceptance_criteria"] = json!([
        "cargo test -p notes-core exits with code 0",
        "Creating, editing and deleting a note persists across an app restart"
    ]);
    let sync = task_json("sync", "Implement note sync", "sync", &["editor"]);
    let mut e2e = task_json("e2e", "Write the sync end-to-end test", "sync", &["sync"]);
    e2e["kind"] = json!("testing");
    e2e["required_skills"] = json!(["testing"]);
    e2e["required_tools"] = json!(["tests.run"]);
    e2e["suggested_owner"] =
        json!({"employee_id": null, "role": null, "skills": ["testing"], "reason": "QA"});
    json!({
        "project_name": "Windows Notes",
        "summary": "A Windows note-taking app with local storage first and device sync second.",
        "assumptions": ["Windows 11 is the only target"],
        "open_questions": [],
        "risks": [{"description": "Sync conflicts lose edits", "severity": "high", "mitigation": "Last-writer-wins with a conflict copy"}],
        "milestones": [
            {"key": "local", "title": "Local notes", "description": "Notes work offline", "exit_criteria": ["Notes can be created, edited and deleted in the installed app on Windows 11"]},
            {"key": "sync", "title": "Sync", "description": "Notes sync between devices", "exit_criteria": ["A note edited on one device appears on a second device within 10 seconds"]}
        ],
        "tasks": [editor, sync, e2e],
        "staffing_gaps": []
    })
}

pub fn critique_json() -> Value {
    json!({
        "findings": [{
            "check": "testing_and_release",
            "severity": "warning",
            "task_keys": ["e2e"],
            "message": "There is no task for packaging an installer."
        }],
        "verdict": "accept"
    })
}

/// The valid plan, parsed and resolved the way the service does it.
pub fn resolved_plan(team: &Team, snapshot: &CompanySnapshot) -> Plan {
    let mut plan: Plan = serde_json::from_value(plan_json(team)).unwrap();
    aai_planner::resolve_plan(&mut plan, OBJECTIVE, snapshot, &Default::default());
    plan
}
