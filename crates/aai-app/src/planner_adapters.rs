//! The three seams `aai-planner` needs, implemented over the rest of the app:
//!
//! * [`CeoModel`]: the model behind a company's CEO, reached through the
//!   router exactly like chat and employee runs (account priority, health,
//!   monthly limits, fallback). Usage is attributed to the CEO.
//! * [`OrgCompanyView`]: the company, its roster and its projects, read from
//!   the organisation and task services.
//! * [`TaskPlanSink`]: creates the approved plan through the task engine,
//!   acting as the owner, with every created entity recorded by its origin so
//!   an interrupted apply resumes without creating anything twice.

use aai_comms::{EntityRefs, NewNotification, NotificationKind, NotificationService, Severity};
use aai_core::id::{CompanyId, EmployeeId, ProjectId, TaskId};
use aai_core::{CoreError, CoreResult};
use aai_gateway::CallContext;
use aai_gateway::types::{ChatRequest, ChatResponse};
use aai_org::{OrgService, RoleKind};
use aai_planner::{
    CompanyProfile, CompanyView, ExistingProject, MemberSkill, MilestoneDraft, Origin, OwnerRole,
    PlanSink, PlannerModel, ProjectDraft, RosterMember, TaskDraft, TaskHold,
};
use aai_router::{Router, RoutingRequest};
use aai_storage::Db;
use aai_tasks::{
    Attachment, MilestoneId, NewMilestone, NewProject, NewTask, ProjectStatus, TaskCategory,
    TaskFilter, TaskService, TaskSpec, TaskStatus, Transition,
};
use async_trait::async_trait;
use std::collections::HashMap;

// ---------------------------------------------------------------------------
// Model
// ---------------------------------------------------------------------------

/// The CEO's model, through the router. The CEO's own model policy (saved
/// routing policy, objective, complexity, preferred models) shapes the choice.
pub(crate) struct CeoModel {
    router: Router,
    ceo: EmployeeId,
    policy: aai_workforce::AgentModelPolicy,
}

impl CeoModel {
    pub(crate) fn new(router: Router, ceo: &aai_org::Employee) -> Self {
        Self {
            router,
            ceo: ceo.id,
            policy: aai_workforce::model_policy(&ceo.profile.model_policy),
        }
    }
}

#[async_trait]
impl PlannerModel for CeoModel {
    async fn complete(&self, request: ChatRequest) -> CoreResult<ChatResponse> {
        let ctx = CallContext {
            employee_id: Some(self.ceo),
            task_id: None,
            purpose: Some("plan".into()),
            ..Default::default()
        };
        let mut routing = RoutingRequest::new(request, "planning")
            .with_preferences(self.policy.preferences.clone())
            .with_context(ctx);
        if let Some(id) = &self.policy.policy_id {
            routing = self.router.apply_policy(id, routing).await?;
        }
        if let Some(o) = self.policy.objective {
            routing = routing.with_objective(o);
        }
        if let Some(c) = self.policy.complexity {
            routing = routing.with_complexity(c);
        }
        Ok(self.router.chat(&routing).await?.response)
    }
}

// ---------------------------------------------------------------------------
// Company view
// ---------------------------------------------------------------------------

pub(crate) struct OrgCompanyView {
    pub(crate) org: OrgService,
    pub(crate) tasks: TaskService,
}

fn owner_role(kind: RoleKind) -> OwnerRole {
    match kind {
        RoleKind::Ceo => OwnerRole::Ceo,
        RoleKind::Director => OwnerRole::Director,
        RoleKind::Manager => OwnerRole::Manager,
        RoleKind::Specialist => OwnerRole::Specialist,
    }
}

#[async_trait]
impl CompanyView for OrgCompanyView {
    async fn company_profile(&self, company: CompanyId) -> CoreResult<Option<CompanyProfile>> {
        match self.org.get_company(company).await {
            Ok(c) => Ok(Some(CompanyProfile {
                id: c.id,
                name: c.name,
                mission: c.mission,
                description: c.description,
                allowed_tools: None,
            })),
            Err(aai_org::OrgError::CompanyNotFound(_)) => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    async fn roster(&self, company: CompanyId) -> CoreResult<Vec<RosterMember>> {
        let departments: HashMap<_, _> = self
            .org
            .list_departments(company)
            .await?
            .into_iter()
            .map(|d| (d.id, d.name))
            .collect();
        let mut open: HashMap<EmployeeId, u32> = HashMap::new();
        for t in self
            .tasks
            .list_tasks(&TaskFilter {
                company: Some(company),
                ..Default::default()
            })
            .await?
        {
            if let Some(a) = t.assignee.filter(|_| !t.status.is_terminal()) {
                *open.entry(a).or_default() += 1;
            }
        }
        let mut roster = Vec::new();
        for e in self.org.list_employees(company, true).await? {
            // Suspended people are on the books but can own nothing.
            let employed = e.is_employed() && e.status != aai_org::EmploymentStatus::Suspended;
            let tools = if employed {
                self.org.effective_tools(e.id).await?
            } else {
                Vec::new()
            };
            roster.push(RosterMember {
                id: e.id,
                name: e.name,
                title: e.title,
                role: owner_role(e.role_kind),
                department: e.department_id.and_then(|d| departments.get(&d).cloned()),
                manager: e.manager_id,
                employed,
                status: e.status.to_string(),
                skills: e
                    .profile
                    .skills
                    .iter()
                    .map(|s| MemberSkill {
                        name: s.name.clone(),
                        level: s.level,
                    })
                    .collect(),
                tools,
                open_tasks: open.get(&e.id).copied().unwrap_or(0),
            });
        }
        Ok(roster)
    }

    async fn existing_projects(&self, company: CompanyId) -> CoreResult<Vec<ExistingProject>> {
        let mut out = Vec::new();
        for p in self.tasks.list_projects(company).await? {
            let progress = self.tasks.project_progress(p.id).await?;
            out.push(ExistingProject {
                id: p.id,
                name: p.name,
                status: p.status.to_string(),
                summary: p.description,
                open_tasks: u32::try_from(progress.counts.remaining).unwrap_or(u32::MAX),
            });
        }
        Ok(out)
    }
}

// ---------------------------------------------------------------------------
// Sink
// ---------------------------------------------------------------------------

/// Settings key under which the id created for an origin is kept.
fn origin_key(origin: &Origin) -> String {
    format!("planner.origin.{}", origin.uri())
}

/// Settings key marking a created task as held for a human (value: the reason).
fn hold_key(task: TaskId) -> String {
    format!("planner.hold.{task}")
}

pub(crate) struct TaskPlanSink {
    pub(crate) db: Db,
    /// The task engine acting as the owner: the owner approved the plan.
    pub(crate) tasks: TaskService,
    pub(crate) notifications: NotificationService,
}

impl TaskPlanSink {
    async fn recorded(&self, origin: &Origin) -> CoreResult<Option<String>> {
        Ok(self
            .db
            .settings()
            .get::<String>(&origin_key(origin))
            .await?)
    }

    async fn record(&self, origin: &Origin, id: &str) -> CoreResult<()> {
        Ok(self
            .db
            .settings()
            .set(&origin_key(origin), &id.to_string())
            .await?)
    }
}

fn parse<T: serde::de::DeserializeOwned>(what: &str, value: &str) -> CoreResult<T> {
    serde_json::from_value(serde_json::Value::String(value.to_string())).map_err(|e| {
        CoreError::Internal(format!("a recorded {what} id is unreadable ({value}): {e}"))
    })
}

/// The planner's and the task engine's vocabularies share snake_case names.
fn same_name<A: serde::Serialize, B: serde::de::DeserializeOwned>(
    what: &str,
    a: A,
) -> CoreResult<B> {
    let v = serde_json::to_value(a).map_err(|e| CoreError::Internal(e.to_string()))?;
    serde_json::from_value(v.clone())
        .map_err(|_| CoreError::Internal(format!("the task engine has no {what} {v}")))
}

#[async_trait]
impl PlanSink for TaskPlanSink {
    async fn find_project(&self, origin: &Origin) -> CoreResult<Option<ProjectId>> {
        self.recorded(origin)
            .await?
            .map(|id| parse("project", &id))
            .transpose()
    }

    async fn create_project(&self, draft: &ProjectDraft) -> CoreResult<ProjectId> {
        let mut new = NewProject::new(draft.company, draft.name.clone());
        new.description = draft.description.clone();
        new.objectives = draft.objectives.clone();
        new.status = Some(ProjectStatus::Planning);
        let project = self.tasks.create_project(new).await?;
        self.record(&draft.origin, &project.id.to_string()).await?;
        Ok(project.id)
    }

    async fn find_milestone(&self, origin: &Origin) -> CoreResult<Option<String>> {
        self.recorded(origin).await
    }

    async fn create_milestone(&self, draft: &MilestoneDraft) -> CoreResult<String> {
        let mut new = NewMilestone::new(draft.company, draft.name.clone());
        new.project = Some(draft.project);
        let mut description = draft.description.trim().to_string();
        if !draft.exit_criteria.is_empty() {
            if !description.is_empty() {
                description.push_str("\n\n");
            }
            description.push_str("Reached when:\n");
            for c in &draft.exit_criteria {
                description.push_str(&format!("- {c}\n"));
            }
        }
        new.description = description;
        let milestone = self.tasks.create_milestone(new).await?;
        let id = milestone.id.to_string();
        self.record(&draft.origin, &id).await?;
        Ok(id)
    }

    async fn find_task(&self, origin: &Origin) -> CoreResult<Option<TaskId>> {
        self.recorded(origin)
            .await?
            .map(|id| parse("task", &id))
            .transpose()
    }

    async fn create_task(&self, draft: &TaskDraft) -> CoreResult<TaskId> {
        let mut description = draft.description.trim().to_string();
        if let Some(note) = draft
            .estimate_note
            .as_deref()
            .filter(|n| !n.trim().is_empty())
        {
            description.push_str(&format!("\n\nEstimate: {note}"));
        }
        let mut new = NewTask::new(draft.company, draft.title.clone());
        new.project = draft.project;
        new.milestone = draft
            .milestone
            .as_deref()
            .map(|m| parse::<MilestoneId>("milestone", m))
            .transpose()?;
        new.description = description;
        new.priority = same_name("priority", draft.priority)?;
        // "Other" is a plan that did not say: the title may.
        new.category = Some(same_name::<_, TaskCategory>("category", draft.kind)?)
            .filter(|c| *c != TaskCategory::Other);
        // Nothing runs before the plan is released.
        new.status = Some(TaskStatus::Planned);
        new.dependencies = draft.dependencies.clone();
        new.assignee = draft.assignee;
        new.spec = TaskSpec {
            kind: Some(draft.kind.as_str().to_string()),
            acceptance_criteria: draft.acceptance_criteria.clone(),
            required_skills: draft.required_skills.clone(),
            required_tools: draft.required_tools.clone(),
            estimated_effort: draft.estimated_effort,
            attachments: vec![Attachment {
                name: "Planning session".into(),
                location: draft.origin.uri(),
                media_type: None,
            }],
            ..Default::default()
        };
        let task = self.tasks.create_task(new).await?;
        if let Some(TaskHold::NeedsHumanApproval { reason }) = &draft.hold {
            self.db.settings().set(&hold_key(task.id), reason).await?;
        }
        self.record(&draft.origin, &task.id.to_string()).await?;
        Ok(task.id)
    }

    async fn release_plan(&self, project: ProjectId, tasks: &[TaskId]) -> CoreResult<()> {
        let p = self.tasks.get_project(project).await?;
        if p.status == ProjectStatus::Planning {
            self.tasks
                .set_project_status(project, ProjectStatus::Active)
                .await?;
        }
        for &id in tasks {
            let task = self.tasks.get_task(id).await?;
            // Only tasks the plan left untouched are released; a second call finds none.
            if task.status != TaskStatus::Planned {
                continue;
            }
            if let Some(reason) = self.db.settings().get::<String>(&hold_key(id)).await? {
                self.tasks
                    .transition(
                        id,
                        Transition::to(TaskStatus::Waiting)
                            .with_reason(format!("Needs your approval before it starts: {reason}")),
                    )
                    .await?;
            } else if self.tasks.task_detail(id).await?.dependencies.is_empty() {
                // Tasks with dependencies become ready by themselves once those complete.
                self.tasks
                    .transition(
                        id,
                        Transition::to(TaskStatus::Ready)
                            .with_reason("Released by the approved plan"),
                    )
                    .await?;
            }
        }
        Ok(())
    }

    async fn add_dependency(&self, task: TaskId, depends_on: TaskId) -> CoreResult<()> {
        self.tasks.add_dependency(task, depends_on).await?;
        Ok(())
    }

    async fn remove_dependency(&self, task: TaskId, depends_on: TaskId) -> CoreResult<()> {
        let detail = self.tasks.task_detail(task).await?;
        if detail.dependencies.iter().any(|d| d.id == depends_on) {
            self.tasks.remove_dependency(task, depends_on).await?;
        }
        Ok(())
    }

    async fn assign_task(&self, task: TaskId, employee: EmployeeId) -> CoreResult<()> {
        if self.tasks.get_task(task).await?.assignee != Some(employee) {
            self.tasks.assign(task, employee).await?;
        }
        Ok(())
    }

    async fn requeue_task(&self, task: TaskId, reason: &str) -> CoreResult<()> {
        let t = self.tasks.get_task(task).await?;
        if matches!(
            t.status,
            TaskStatus::Blocked | TaskStatus::Failed | TaskStatus::Waiting
        ) {
            self.tasks
                .transition(
                    task,
                    Transition::to(TaskStatus::Ready).with_reason(format!("Re-planned: {reason}")),
                )
                .await?;
        }
        Ok(())
    }

    async fn supersede_task(&self, task: TaskId, replacements: &[TaskId]) -> CoreResult<()> {
        let detail = self.tasks.task_detail(task).await?;
        for dependent in &detail.dependents {
            for &r in replacements {
                self.tasks.add_dependency(dependent.id, r).await?;
            }
            self.tasks.remove_dependency(dependent.id, task).await?;
        }
        if !detail.task.status.is_terminal() {
            self.tasks
                .transition(
                    task,
                    Transition::to(TaskStatus::Cancelled)
                        .with_reason("Split into new tasks by re-planning"),
                )
                .await?;
        }
        Ok(())
    }

    async fn escalate_to_owner(
        &self,
        task: TaskId,
        question: &str,
        options: &[String],
    ) -> CoreResult<()> {
        let t = self.tasks.get_task(task).await?;
        let mut body = question.to_string();
        if !options.is_empty() {
            body.push_str(&format!("\nOptions: {}", options.join("; ")));
        }
        let mut n = NewNotification::new(
            NotificationKind::SystemNotice,
            Severity::Warning,
            format!("A question about \"{}\"", t.title),
        )
        .body(body);
        n.entities = EntityRefs {
            task: Some(task),
            company: Some(t.company),
            project: t.project,
            ..Default::default()
        };
        // One question per task and wording; asking again does not pile up.
        n.dedupe_key = Some(format!("planner-question:{task}:{question}"));
        self.notifications
            .notify(n)
            .await
            .map_err(CoreError::from)?;
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// The main assistant's planning desk
// ---------------------------------------------------------------------------

/// How the main assistant starts and reads planning sessions: like
/// [`crate::AppCore::plan_start`], the company's CEO drafts through the
/// router, or through its coding app when it works in one. The owner already authorised the request that led here (the
/// assistant's `send` or `confirm_proposal`), so the session is requested by
/// that owner; their user id is recorded on each authorised request.
#[derive(Clone)]
pub(crate) struct AssistantPlanningDesk {
    pub planner: aai_planner::PlannerService,
    pub org: OrgService,
    pub router: Router,
    pub emergency_stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
    /// The user id of the owner who last sent the assistant a request.
    pub owner: std::sync::Arc<std::sync::RwLock<Option<String>>>,
    /// For a boss who works in a coding app; set once the app is built.
    pub boss_cli: std::sync::Arc<std::sync::OnceLock<crate::boss_planner::BossCli>>,
}

/// Who a planning session is requested by when no owner has been recorded
/// in this process yet (follow-up only reads sessions; starting one always
/// follows an authorised request).
const ASSISTANT_PLANNING_OWNER: &str = "owner";

impl AssistantPlanningDesk {
    fn owner_id(&self) -> String {
        self.owner
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
            .unwrap_or_else(|| ASSISTANT_PLANNING_OWNER.to_string())
    }
}

#[async_trait]
impl aai_assistant::PlanningDesk for AssistantPlanningDesk {
    async fn start(
        &self,
        company: CompanyId,
        objective: &str,
    ) -> CoreResult<aai_planner::PlanSessionId> {
        if self
            .emergency_stop
            .load(std::sync::atomic::Ordering::SeqCst)
        {
            return Err(crate::stop_refusal(
                "the emergency stop is engaged; no plan is drafted until it is released",
            ));
        }
        let ceo = self
            .org
            .list_employees(company, false)
            .await?
            .into_iter()
            .find(|e| {
                e.role_kind == RoleKind::Ceo && e.status != aai_org::EmploymentStatus::Suspended
            })
            .ok_or_else(|| crate::planning::no_boss(company))?;
        let model =
            crate::boss_planner::ceo_planner_model(&self.router, self.boss_cli.get(), &ceo).await?;
        let planner = self.planner.clone().with_model(model);
        let session = planner
            .start_session(aai_planner::NewSession {
                company,
                requested_by: aai_planner::PlannerActor::owner(self.owner_id()),
                objective: objective.to_string(),
                context: Vec::new(),
            })
            .await?;
        Ok(session.id)
    }

    async fn session(
        &self,
        id: aai_planner::PlanSessionId,
    ) -> CoreResult<Option<aai_assistant::PlanBrief>> {
        match self.planner.session(id).await {
            Ok(s) => Ok(Some(aai_assistant::PlanBrief::from(&s))),
            Err(aai_planner::PlannerError::NotFound { .. }) => Ok(None),
            Err(e) => Err(CoreError::from(e)),
        }
    }

    async fn sessions(&self, company: CompanyId) -> CoreResult<Vec<aai_assistant::PlanBrief>> {
        Ok(self
            .planner
            .sessions(company)
            .await?
            .iter()
            .map(aai_assistant::PlanBrief::from)
            .collect())
    }
}
