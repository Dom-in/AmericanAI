//! Applying an approved plan through the sink: once, in dependency order,
//! resumable after an interruption without creating anything twice.

use super::PlannerService;
use super::draft::event_payload;
use crate::error::{PlannerError, PlannerResult};
use crate::graph::Graph;
use crate::ids::PlanSessionId;
use crate::plan::{Estimate, EstimateUnit, PlanTask};
use crate::session::{ApplyReport, SessionStatus};
use crate::view::{
    ItemKind, MilestoneDraft, Origin, OriginScope, PlanSink, ProjectDraft, TaskDraft, TaskHold,
};
use aai_core::id::{CompanyId, ProjectId, TaskId};
use aai_core::{CoreResult, EventKind};
use serde_json::json;
use std::collections::{BTreeMap, HashMap};
use std::future::Future;

/// Key of the single project item of a session.
pub(crate) const PROJECT_KEY: &str = "project";
/// Item kind of a recorded non-creating step (release, supersede, ...).
pub(crate) const STEP: &str = "step";

pub(crate) fn sink_error(e: aai_core::CoreError) -> PlannerError {
    PlannerError::Sink(e.to_string())
}

fn parse_id<T: std::str::FromStr>(what: &str, text: &str) -> PlannerResult<T>
where
    T::Err: std::fmt::Display,
{
    text.parse::<T>().map_err(|e| {
        PlannerError::ApplyInconsistent(format!("recorded {what} id {text:?} is not valid: {e}"))
    })
}

pub(crate) fn estimate_note(e: &Estimate) -> String {
    let unit = match e.unit {
        EstimateUnit::Points => "points",
        EstimateUnit::Hours => "hours",
        EstimateUnit::Days => "days",
    };
    format!("Estimate: {} {unit}. Basis: {}", e.value, e.basis.trim())
}

/// The draft for one plan task, without its dependencies.
pub(crate) fn task_draft(
    origin: Origin,
    company: CompanyId,
    project: Option<ProjectId>,
    milestone: Option<String>,
    task: &PlanTask,
    dependencies: Vec<TaskId>,
) -> TaskDraft {
    TaskDraft {
        origin,
        company,
        project,
        milestone,
        title: task.title.trim().to_string(),
        description: task.description.clone(),
        kind: task.kind,
        priority: task.priority,
        acceptance_criteria: task.acceptance_criteria.clone(),
        required_skills: task.required_skills.clone(),
        required_tools: task.required_tools.clone(),
        estimated_effort: task.estimate.as_ref().map(|e| e.value),
        estimate_note: task.estimate.as_ref().map(estimate_note),
        dependencies,
        assignee: task.owner_id(),
        hold: task
            .needs_human_approval
            .then(|| TaskHold::NeedsHumanApproval {
                reason: task.approval_reason.clone().unwrap_or_default(),
            }),
    }
}

/// The key -> created-id map of one session or replan, kept in step with the
/// database as items are created.
pub(crate) struct Applier<'a> {
    service: &'a PlannerService,
    scope: OriginScope,
    recorded: HashMap<(String, String), String>,
    pub created_now: usize,
    pub reused: usize,
}

impl<'a> Applier<'a> {
    pub async fn load(service: &'a PlannerService, scope: OriginScope) -> PlannerResult<Self> {
        let recorded = service
            .store()
            .applied_items(scope)
            .await?
            .into_iter()
            .map(|i| ((i.kind, i.key), i.created_id))
            .collect();
        Ok(Self {
            service,
            scope,
            recorded,
            created_now: 0,
            reused: 0,
        })
    }

    pub fn origin(&self, kind: ItemKind, key: &str) -> Origin {
        Origin {
            scope: self.scope,
            kind,
            key: key.to_string(),
        }
    }

    fn recorded(&self, kind: &str, key: &str) -> Option<&str> {
        self.recorded
            .get(&(kind.to_string(), key.to_string()))
            .map(String::as_str)
    }

    async fn record(&mut self, kind: &str, key: &str, id: &str) -> PlannerResult<()> {
        self.service
            .store()
            .record_applied(self.scope, kind, key, id, self.service.now())
            .await?;
        self.recorded
            .insert((kind.to_string(), key.to_string()), id.to_string());
        Ok(())
    }

    /// Make sure the entity for `origin` exists exactly once and return its id.
    ///
    /// The sink is always asked first what it has for the origin:
    /// * recorded here and found there with the same id: nothing to do;
    /// * recorded here but missing or different there: the work was changed
    ///   behind the planner's back, which is reported, not papered over;
    /// * not recorded but found: an earlier call created it and was
    ///   interrupted before recording; it is adopted;
    /// * neither: it is created, and recorded before anything else happens.
    pub async fn ensure<Find, Create, CreateFut>(
        &mut self,
        origin: &Origin,
        find: Find,
        create: Create,
    ) -> PlannerResult<String>
    where
        Find: Future<Output = CoreResult<Option<String>>>,
        Create: FnOnce() -> CreateFut,
        CreateFut: Future<Output = CoreResult<String>>,
    {
        let kind = origin.kind.as_str();
        let found = find.await.map_err(sink_error)?;
        if let Some(recorded) = self.recorded(kind, &origin.key) {
            return match found {
                Some(f) if f == recorded => {
                    self.reused += 1;
                    Ok(f)
                }
                Some(f) => Err(PlannerError::ApplyInconsistent(format!(
                    "{origin} was recorded as {recorded} but the sink reports {f}"
                ))),
                None => Err(PlannerError::ApplyInconsistent(format!(
                    "{origin} was created as {recorded} but no longer exists; it was removed outside the planner"
                ))),
            };
        }
        let id = match found {
            Some(f) => {
                self.reused += 1;
                f
            }
            None => {
                let id = create().await.map_err(sink_error)?;
                self.created_now += 1;
                id
            }
        };
        self.record(kind, &origin.key, &id).await?;
        Ok(id)
    }

    pub async fn ensure_task(
        &mut self,
        sink: &dyn PlanSink,
        draft: &TaskDraft,
    ) -> PlannerResult<TaskId> {
        let id = self
            .ensure(
                &draft.origin,
                async { Ok(sink.find_task(&draft.origin).await?.map(|i| i.to_string())) },
                || async { Ok(sink.create_task(draft).await?.to_string()) },
            )
            .await?;
        parse_id("task", &id)
    }

    /// Run a non-creating step once: skipped when already recorded as done.
    pub async fn step<Fut>(&mut self, key: &str, run: impl FnOnce() -> Fut) -> PlannerResult<()>
    where
        Fut: Future<Output = CoreResult<()>>,
    {
        if self.recorded(STEP, key).is_some() {
            return Ok(());
        }
        run().await.map_err(sink_error)?;
        self.record(STEP, key, "done").await
    }

    /// Key -> id of every recorded item of a kind.
    pub fn items(&self, kind: ItemKind) -> BTreeMap<String, String> {
        self.recorded
            .iter()
            .filter(|((k, _), _)| k == kind.as_str())
            .map(|((_, key), id)| (key.clone(), id.clone()))
            .collect()
    }
}

fn report_from(
    applier: &Applier<'_>,
    session: PlanSessionId,
    already_applied: bool,
) -> PlannerResult<ApplyReport> {
    let project = applier
        .recorded(ItemKind::Project.as_str(), PROJECT_KEY)
        .ok_or_else(|| {
            PlannerError::ApplyInconsistent(format!(
                "planning session {session} has no recorded project"
            ))
        })?;
    let mut tasks = BTreeMap::new();
    for (key, id) in applier.items(ItemKind::Task) {
        tasks.insert(key, parse_id::<TaskId>("task", &id)?);
    }
    Ok(ApplyReport {
        session,
        project: parse_id("project", project)?,
        milestones: applier.items(ItemKind::Milestone),
        tasks,
        created_now: applier.created_now,
        reused: applier.reused,
        already_applied,
    })
}

impl PlannerService {
    /// Create the approved plan's project, milestones and tasks through the sink.
    ///
    /// * Nothing is applied unless the session is `Approved`.
    /// * Tasks are created in dependency order, each with its dependencies
    ///   and proposed owner, in a state in which nothing runs; only when
    ///   everything exists is the plan released.
    /// * Every created id is recorded as soon as it is known. If the call is
    ///   interrupted the session stays `Approved`; calling `apply` again
    ///   continues where it stopped and creates nothing twice.
    /// * A session that is already `Applied` returns its report without
    ///   touching the sink.
    pub async fn apply(&self, id: PlanSessionId) -> PlannerResult<ApplyReport> {
        let _guard = self.apply_guard().await;
        let session = self.store().session(id).await?;
        let scope = OriginScope::Session(id);
        match session.status {
            SessionStatus::Applied => {
                let applier = Applier::load(self, scope).await?;
                return report_from(&applier, id, true);
            }
            SessionStatus::Approved => {}
            SessionStatus::Drafting
            | SessionStatus::NeedsAnswers
            | SessionStatus::AwaitingApproval => {
                return Err(PlannerError::ApprovalRequired(format!(
                    "planning session {id} is {}; nothing is applied before the plan is approved",
                    session.status
                )));
            }
            SessionStatus::Rejected | SessionStatus::Failed => {
                return Err(PlannerError::InvalidState {
                    action: "apply the plan",
                    subject: format!("planning session {id}"),
                    status: session.status.to_string(),
                });
            }
        }
        let sink = self.sink()?.clone();
        let sink = sink.as_ref();
        let revision = session.approved_revision().ok_or_else(|| {
            PlannerError::ApprovalRequired(format!(
                "planning session {id} has no approved revision"
            ))
        })?;
        let plan = &revision.plan;

        let mut graph = Graph::new();
        for t in &plan.tasks {
            graph.add(t.key.as_str(), t.depends_on.iter().map(String::as_str));
        }
        let order = graph.topological().ok_or_else(|| {
            PlannerError::ApplyInconsistent(format!(
                "the approved plan of session {id} has a dependency cycle"
            ))
        })?;

        let mut applier = Applier::load(self, scope).await?;

        // Project.
        let project_draft = ProjectDraft {
            origin: applier.origin(ItemKind::Project, PROJECT_KEY),
            company: session.company,
            name: plan.project_name.trim().to_string(),
            description: plan.summary.clone(),
            objectives: vec![plan.objective.clone()],
        };
        let project = applier
            .ensure(
                &project_draft.origin,
                async {
                    Ok(sink
                        .find_project(&project_draft.origin)
                        .await?
                        .map(|i| i.to_string()))
                },
                || async { Ok(sink.create_project(&project_draft).await?.to_string()) },
            )
            .await?;
        let project: ProjectId = parse_id("project", &project)?;

        // Milestones, in plan order.
        let mut milestone_ids: HashMap<&str, String> = HashMap::new();
        for (i, m) in plan.milestones.iter().enumerate() {
            let draft = MilestoneDraft {
                origin: applier.origin(ItemKind::Milestone, &m.key),
                company: session.company,
                project,
                name: m.title.trim().to_string(),
                description: m.description.clone(),
                exit_criteria: m.exit_criteria.clone(),
                order: u32::try_from(i).unwrap_or(u32::MAX),
            };
            let mid = applier
                .ensure(
                    &draft.origin,
                    async { sink.find_milestone(&draft.origin).await },
                    || async { sink.create_milestone(&draft).await },
                )
                .await?;
            milestone_ids.insert(m.key.as_str(), mid);
        }

        // Tasks, prerequisites first.
        let mut task_ids: HashMap<&str, TaskId> = HashMap::new();
        for key in order {
            let task = plan.task(key).ok_or_else(|| {
                PlannerError::ApplyInconsistent(format!("task '{key}' vanished from the plan"))
            })?;
            let mut dependencies = Vec::with_capacity(task.depends_on.len());
            for d in &task.depends_on {
                let dep = task_ids.get(d.as_str()).copied().ok_or_else(|| {
                    PlannerError::ApplyInconsistent(format!(
                        "task '{key}' depends on '{d}', which was not created"
                    ))
                })?;
                if !dependencies.contains(&dep) {
                    dependencies.push(dep);
                }
            }
            let draft = task_draft(
                applier.origin(ItemKind::Task, key),
                session.company,
                Some(project),
                milestone_ids.get(task.milestone.as_str()).cloned(),
                task,
                dependencies,
            );
            let created = applier.ensure_task(sink, &draft).await?;
            task_ids.insert(key, created);
        }

        // Everything exists: let work start where dependencies allow.
        let all: Vec<TaskId> = plan
            .tasks
            .iter()
            .filter_map(|t| task_ids.get(t.key.as_str()).copied())
            .collect();
        applier
            .step("release", || async {
                sink.release_plan(project, &all).await
            })
            .await?;

        self.store().mark_applied(id, project, self.now()).await?;
        tracing::info!(session = %id, project = %project, tasks = all.len(), "plan applied");
        self.publish(
            EventKind::ProjectUpdated,
            format!(
                "Plan applied to project \"{}\": {} task(s) in {} milestone(s)",
                plan.project_name.trim(),
                all.len(),
                plan.milestones.len()
            ),
            event_payload(
                "plan_applied",
                json!({
                    "session_id": id,
                    "company_id": session.company,
                    "project_id": project,
                    "task_ids": all,
                }),
            ),
        );
        report_from(&applier, id, false)
    }
}
