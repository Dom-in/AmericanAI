//! Boss autopilot: the owner gives the CEO one goal, and the company gets on
//! with it.
//!
//! One click by a signed-in owner does what the owner would otherwise click
//! through step by step, in the same order and through the same checked,
//! audited calls:
//!
//! 1. The CEO drafts a plan for the goal ([`AppCore::plan_start`]), told to
//!    make reasonable assumptions instead of asking.
//! 2. For each staffing gap in the plan, the best matching job profile is
//!    hired on the cheapest connected model that is rated for the job
//!    ([`AppCore::job_hire_confirm`]). The recruitment engine may answer that
//!    someone employed already covers it; then that employee is used. At most
//!    [`AutopilotLimits::max_hires`] people are hired.
//! 3. The plan is approved and applied ([`AppCore::plan_approve`]).
//! 4. Tasks nobody owns go to whoever was hired for their gap, and the tasks
//!    that can start are started ([`AppCore::start_task_work`]).
//!
//! After that the project is on autopilot: each time work on one of its
//! tasks ends, and on the work timer (so also after a restart), tasks that
//! have become ready are assigned and started, until every task is closed.
//!
//! What autopilot never does on its own, and reports instead:
//! * answer the CEO's questions. A plan that asks something blocking waits
//!   for the owner; "Hand to autopilot" on the plan continues afterwards;
//! * hire on a model nobody has rated, or for a job that needs a stated
//!   purpose and confirmed rights (such as reverse engineering);
//! * start a task that needs a person's approval first.
//!
//! Everything else applies as to any work: budgets and the budget gate,
//! pauses, the emergency stop, tool approvals and the hard-refused list.

use crate::AppCore;
use crate::change_audit::ChangeRecord;
use crate::jobs::{HireModelRef, HireOutcome, ProfileHire};
use aai_comms::{EntityRefs, NewNotification, NotificationKind, Severity};
use aai_core::id::{CompanyId, EmployeeId, ProjectId, TaskId};
use aai_core::{CoreError, CoreResult, Event, EventKind};
use aai_org::RoleKind;
use aai_planner::{ContextDocument, PlanSessionId, PlanningSession, SessionStatus};
use aai_security::Actor;
use aai_tasks::{TaskFilter, TaskStatus};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::BTreeMap;
use std::sync::OnceLock;

/// Settings key of the projects on autopilot.
const RECORDS_KEY: &str = "autopilot.projects";
/// Most people one goal may hire, whatever the owner asks for.
pub const MAX_HIRES_CEILING: u32 = 10;
/// Hires when the owner does not say.
pub const DEFAULT_MAX_HIRES: u32 = 3;
/// Most tasks of one project started in one pass. The company's own limit
/// on work at once applies as well.
const STARTS_PER_PASS: usize = 20;

/// What the CEO is told when it plans for autopilot.
const PLANNING_NOTE: &str = "The owner handed this goal to autopilot: the plan is carried out without the owner reviewing it first. \
Make reasonable assumptions and write them under assumptions instead of asking open questions; ask only when a wrong guess would waste most of the work or cause harm. \
Name the skills each task needs, so that missing people can be hired for them. \
Order the work so that research and design come before the changes that depend on them.";

/// The owner's limits for one goal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct AutopilotLimits {
    /// At most this many new employees (clamped to [`MAX_HIRES_CEILING`]).
    pub max_hires: u32,
}

impl Default for AutopilotLimits {
    fn default() -> Self {
        Self {
            max_hires: DEFAULT_MAX_HIRES,
        }
    }
}

/// Where a goal on autopilot stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AutopilotState {
    /// The CEO asked something that blocks the plan; the owner answers on the plan.
    NeedsAnswers,
    /// No valid plan came out; the plan page says why and can try again.
    PlanFailed,
    /// The work is under way and continues by itself.
    Running,
    /// Switched off by the owner. Work under way is not stopped by it.
    Stopped,
    /// Every task of the project is closed.
    Finished,
}

/// Someone autopilot hired, or found already employed, for a gap.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AutopilotHire {
    pub skill: String,
    pub job_title: String,
    pub employee_id: EmployeeId,
    pub employee_name: String,
    /// The model they run on; `None` when an employee was reused.
    pub model: Option<String>,
    /// Already employed: nobody new was hired.
    pub reused: bool,
}

/// A gap autopilot did not fill, and why.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AutopilotGap {
    pub skill: String,
    pub reason: String,
}

/// A task that did not start, and why.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NotStarted {
    pub task_id: TaskId,
    pub title: String,
    pub reason: String,
}

/// What one autopilot step did.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AutopilotReport {
    pub state: AutopilotState,
    pub session: PlanningSession,
    pub project_id: Option<ProjectId>,
    pub hires: Vec<AutopilotHire>,
    pub gaps_left: Vec<AutopilotGap>,
    pub started: Vec<TaskId>,
    pub not_started: Vec<NotStarted>,
}

/// A project on autopilot, as stored.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AutopilotRecord {
    pub project_id: ProjectId,
    pub company_id: CompanyId,
    pub session_id: PlanSessionId,
    pub goal: String,
    pub state: AutopilotState,
    pub hires: Vec<AutopilotHire>,
    pub started_at: DateTime<Utc>,
    #[serde(default)]
    pub finished_at: Option<DateTime<Utc>>,
    /// Tasks autopilot has started. Each is started by autopilot once: a
    /// task the owner stopped, or that failed, is not started again behind
    /// their back (interrupted runs are continued by the app's recovery).
    #[serde(default)]
    pub started_tasks: Vec<TaskId>,
}

/// A project on autopilot with how far it has come, for the screen.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AutopilotProgress {
    #[serde(flatten)]
    pub record: AutopilotRecord,
    pub tasks_total: usize,
    pub tasks_done: usize,
    pub tasks_working: usize,
    /// Tasks waiting for a person (an approval, an answer, a review).
    pub tasks_waiting: usize,
    pub tasks_failed: usize,
}

/// Writes to the stored records go one at a time: work ending on two tasks
/// at once must not lose an update.
fn records_lock() -> &'static tokio::sync::Mutex<()> {
    static LOCK: OnceLock<tokio::sync::Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| tokio::sync::Mutex::new(()))
}

impl AppCore {
    /// Give the company's CEO one goal and let the company carry it out. See
    /// the module documentation. Only a signed-in owner or admin may.
    pub async fn autopilot_start(
        &self,
        actor: &Actor,
        company: CompanyId,
        goal: &str,
        limits: AutopilotLimits,
    ) -> CoreResult<AutopilotReport> {
        crate::jobs::hiring_human(actor, company)?;
        let note = ContextDocument {
            title: "How to plan for autopilot".into(),
            text: PLANNING_NOTE.into(),
        };
        let session = self
            .plan_start_with(actor, company, goal, vec![note])
            .await?;
        self.autopilot_session(actor, session.id, limits).await
    }

    /// Carry out a drafted plan on autopilot: hire for its gaps, approve it
    /// and start the work ("Hand to autopilot" on a plan). A plan that still
    /// needs answers or failed is returned as it is, with nothing done.
    pub async fn autopilot_session(
        &self,
        actor: &Actor,
        session_id: PlanSessionId,
        limits: AutopilotLimits,
    ) -> CoreResult<AutopilotReport> {
        let session = self.planner.session(session_id).await?;
        crate::jobs::hiring_human(actor, session.company)?;
        self.ensure_running()?;
        let waiting = |state| AutopilotReport {
            state,
            session: session.clone(),
            project_id: session.project,
            hires: Vec::new(),
            gaps_left: Vec::new(),
            started: Vec::new(),
            not_started: Vec::new(),
        };
        match session.status {
            SessionStatus::NeedsAnswers => return Ok(waiting(AutopilotState::NeedsAnswers)),
            SessionStatus::Failed | SessionStatus::Drafting => {
                return Ok(waiting(AutopilotState::PlanFailed));
            }
            SessionStatus::Rejected => {
                return Err(CoreError::Conflict(
                    "this plan was rejected; ask the boss for a new one".into(),
                ));
            }
            SessionStatus::AwaitingApproval | SessionStatus::Approved | SessionStatus::Applied => {}
        }
        let company = session.company;
        let plan = session
            .latest()
            .map(|r| r.plan.clone())
            .ok_or_else(|| CoreError::Invalid("the plan has no draft yet".into()))?;

        // 2. People for the gaps (not again for a plan already applied).
        let (hires, gaps_left) = if session.status == SessionStatus::AwaitingApproval {
            self.autopilot_staff(actor, company, &plan, limits).await
        } else {
            (Vec::new(), Vec::new())
        };

        // 3. Approve and create the work. A plan already applied is only read:
        //    `apply` returns what it created without creating anything.
        let approval = if session.status == SessionStatus::Applied {
            crate::PlanApproval {
                report: self.planner.apply(session_id).await?,
                session: session.clone(),
            }
        } else {
            self.plan_approve(actor, session_id).await?
        };
        let project = approval.report.project;

        // 4. Owners for the tasks of each filled gap.
        let by_skill: BTreeMap<String, EmployeeId> = hires
            .iter()
            .map(|h| (h.skill.to_lowercase(), h.employee_id))
            .collect();
        let owner_tasks = self.owner_tasks();
        for gap in &plan.staffing_gaps {
            let Some(&employee) = by_skill.get(&gap.skill.to_lowercase()) else {
                continue;
            };
            for key in &gap.needed_by {
                let Some(&task) = approval.report.tasks.get(key) else {
                    continue;
                };
                let unowned = self
                    .tasks
                    .get_task(task)
                    .await
                    .is_ok_and(|t| t.assignee.is_none());
                if unowned && let Err(e) = owner_tasks.assign(task, employee).await {
                    tracing::warn!(task = %task, error = %e, "autopilot could not assign a task to the hire for its gap");
                }
            }
        }

        let record = AutopilotRecord {
            project_id: project,
            company_id: company,
            session_id,
            goal: session.objective.clone(),
            state: AutopilotState::Running,
            hires: hires.clone(),
            started_at: aai_core::now(),
            finished_at: None,
            started_tasks: Vec::new(),
        };
        // Handed over again: the stored record (what was hired and started)
        // stays, and autopilot is on again.
        if self.autopilot_record(project).await?.is_some() {
            self.autopilot_update(project, None, |r| {
                if r.state == AutopilotState::Stopped {
                    r.state = AutopilotState::Running;
                }
            })
            .await?;
        } else {
            self.autopilot_update(project, Some(record), |_| {}).await?;
        }
        self.record_change(
            actor,
            ChangeRecord::new("autopilot.start", "project")
                .id(project)
                .company(company)
                .details(json!({
                    "goal": session.objective,
                    "session": session_id,
                    "max_hires": limits.max_hires.min(MAX_HIRES_CEILING),
                    "hired": hires.iter().filter(|h| !h.reused).map(|h| &h.employee_name).collect::<Vec<_>>(),
                    "gaps_left": gaps_left.iter().map(|g| &g.skill).collect::<Vec<_>>(),
                })),
        )
        .await;

        let (started, not_started) = self.autopilot_advance(project).await?;
        Ok(AutopilotReport {
            state: self
                .autopilot_record(project)
                .await?
                .map_or(AutopilotState::Running, |r| r.state),
            session: approval.session,
            project_id: Some(project),
            hires,
            gaps_left,
            started,
            not_started,
        })
    }

    /// Switch autopilot off for a project. Work under way goes on; nothing
    /// new is started by autopilot afterwards.
    pub async fn autopilot_stop(&self, actor: &Actor, project: ProjectId) -> CoreResult<()> {
        let Some(record) = self.autopilot_record(project).await? else {
            return Err(CoreError::not_found("autopilot project", project));
        };
        crate::jobs::hiring_human(actor, record.company_id)?;
        let mut switched = false;
        self.autopilot_update(project, None, |r| {
            if r.state == AutopilotState::Running {
                r.state = AutopilotState::Stopped;
                switched = true;
            }
        })
        .await?;
        if switched {
            self.record_change(
                actor,
                ChangeRecord::new("autopilot.stop", "project")
                    .id(project)
                    .company(record.company_id),
            )
            .await;
        }
        Ok(())
    }

    /// The company's projects on autopilot, newest first, with progress.
    pub async fn autopilot_list(&self, company: CompanyId) -> CoreResult<Vec<AutopilotProgress>> {
        let mut out = Vec::new();
        for record in self.autopilot_records().await? {
            if record.company_id != company {
                continue;
            }
            let tasks = self.project_tasks(record.project_id).await?;
            let count =
                |f: &dyn Fn(TaskStatus) -> bool| tasks.iter().filter(|t| f(t.status)).count();
            out.push(AutopilotProgress {
                tasks_total: tasks.len(),
                tasks_done: count(&|s| matches!(s, TaskStatus::Completed | TaskStatus::Cancelled)),
                tasks_working: tasks.iter().filter(|t| self.is_task_running(t.id)).count(),
                tasks_waiting: count(&|s| {
                    matches!(
                        s,
                        TaskStatus::Waiting | TaskStatus::Blocked | TaskStatus::Reviewing
                    )
                }),
                tasks_failed: count(&|s| s == TaskStatus::Failed),
                record,
            });
        }
        out.sort_by_key(|p| std::cmp::Reverse(p.record.started_at));
        Ok(out)
    }

    /// Work on `task` ended: carry its project on, if it is on autopilot.
    ///
    /// Boxed: it starts workers, whose workers call it again when they end.
    pub(crate) fn autopilot_work_ended(
        &self,
        task: TaskId,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send + '_>> {
        Box::pin(async move {
            if self.is_stopped() {
                return;
            }
            let Ok(t) = self.tasks.get_task(task).await else {
                return;
            };
            let Some(project) = t.project else { return };
            match self.autopilot_record(project).await {
                Ok(Some(r)) if r.state == AutopilotState::Running => {}
                Ok(_) => return,
                Err(e) => {
                    tracing::warn!(project = %project, error = %e, "could not read whether a project is on autopilot");
                    return;
                }
            }
            if let Err(e) = self.autopilot_advance(project).await {
                tracing::warn!(project = %project, error = %e, "autopilot could not carry on a project");
            }
        })
    }

    /// On the work timer: carry every running autopilot project on.
    pub async fn autopilot_tick(&self) -> CoreResult<()> {
        if self.is_stopped() {
            return Ok(());
        }
        for record in self.autopilot_records().await? {
            if record.state == AutopilotState::Running {
                self.autopilot_advance(record.project_id).await?;
            }
        }
        Ok(())
    }

    // ---- the steps ------------------------------------------------------

    /// Hire (or find) someone for each gap of the plan, within the limit.
    async fn autopilot_staff(
        &self,
        actor: &Actor,
        company: CompanyId,
        plan: &aai_planner::Plan,
        limits: AutopilotLimits,
    ) -> (Vec<AutopilotHire>, Vec<AutopilotGap>) {
        let max = limits.max_hires.min(MAX_HIRES_CEILING);
        let mut hires: Vec<AutopilotHire> = Vec::new();
        let mut left = Vec::new();
        let mut hired = 0u32;
        for gap in &plan.staffing_gaps {
            // The work the gap is for says more than the skill's name alone.
            let mut text = gap.skill.clone();
            for task in plan.tasks.iter().filter(|t| gap.needed_by.contains(&t.key)) {
                text.push_str(&format!("\n{}\n{}", task.title, task.description));
            }
            let matches = match self
                .jobs
                .matching(&text, std::slice::from_ref(&gap.skill))
                .await
            {
                Ok(m) => m,
                Err(e) => {
                    left.push(AutopilotGap {
                        skill: gap.skill.clone(),
                        reason: format!("the job profiles could not be read: {e}"),
                    });
                    continue;
                }
            };
            let mut outcome: Result<AutopilotHire, String> =
                Err("no job profile fits this skill".to_string());
            for m in matches.iter().filter(|m| m.worth_proposing()) {
                // The same job hired for an earlier gap covers this one too.
                if let Some(h) = hires.iter().find(|h| h.job_title == m.title) {
                    outcome = Ok(AutopilotHire {
                        skill: gap.skill.clone(),
                        reused: true,
                        ..h.clone()
                    });
                    break;
                }
                match self
                    .autopilot_hire_one(actor, company, &m.profile_id, hired < max)
                    .await
                {
                    Ok(Some(h)) => {
                        outcome = Ok(AutopilotHire {
                            skill: gap.skill.clone(),
                            ..h
                        });
                        break;
                    }
                    // This job cannot be hired now; a weaker match may.
                    Ok(None) => continue,
                    Err(reason) => outcome = Err(reason),
                }
            }
            match outcome {
                Ok(h) => {
                    if !h.reused {
                        hired += 1;
                    }
                    hires.push(h);
                }
                Err(reason) => left.push(AutopilotGap {
                    skill: gap.skill.clone(),
                    reason,
                }),
            }
        }
        (hires, left)
    }

    /// Hire from one profile on the cheapest rated model fit for it.
    /// `Ok(None)`: this profile cannot be hired now (try the next). `Err`:
    /// why, for the report, when no profile works out.
    async fn autopilot_hire_one(
        &self,
        actor: &Actor,
        company: CompanyId,
        profile_id: &str,
        may_hire: bool,
    ) -> Result<Option<AutopilotHire>, String> {
        let profile = self.jobs.get(profile_id).await.map_err(|e| e.to_string())?;
        if profile.spec.requires_authorisation {
            return Err(format!(
                "\"{}\" needs you to state a purpose and confirm your rights; hire it yourself",
                profile.title()
            ));
        }
        // No new people: someone employed may still cover the job, whatever
        // models are connected (they keep the model they have).
        if !may_hire {
            if let Ok(preview) = self.job_hire_preview(profile_id, company, None).await
                && let aai_org::RecruitmentDecision::UseExisting { employee, .. } = preview.decision
            {
                return Ok(Some(AutopilotHire {
                    skill: String::new(),
                    job_title: profile.title().to_string(),
                    employee_id: employee.id,
                    employee_name: employee.name,
                    model: None,
                    reused: true,
                }));
            }
            return Err("the hiring limit for this goal was reached".into());
        }
        let models = self
            .job_hire_models(profile_id, company)
            .await
            .map_err(|e| e.to_string())?;
        // Cheapest first: the job's minimum level already says what is enough.
        let chosen = models
            .iter()
            .filter(|m| m.eligible)
            .min_by_key(|m| m.tier.rank().unwrap_or(u8::MAX));
        let Some(chosen) = chosen else {
            let unrated = models.iter().any(|m| m.unrated_choice);
            return Err(if unrated {
                format!(
                    "no rated model is good enough for \"{}\"; rate a model, or hire it yourself on an unrated one",
                    profile.title()
                )
            } else {
                format!("no connected model can run \"{}\"", profile.title())
            });
        };
        let hire = ProfileHire {
            profile_id: profile.id.clone(),
            profile_version: profile.version,
            company_id: company,
            department_id: None,
            manager_id: None,
            name: None,
            model: HireModelRef {
                provider: chosen.provider.clone(),
                model_id: chosen.model_id.clone(),
                account_id: chosen.account_id,
            },
            stated_purpose: None,
            accept_unrated: false,
            accept_warnings: false,
        };
        match self.job_hire_confirm(actor, &hire).await {
            Ok(HireOutcome::Hired {
                employee_id,
                employee_name,
                ..
            }) => Ok(Some(AutopilotHire {
                skill: String::new(),
                job_title: profile.title().to_string(),
                employee_id,
                employee_name,
                model: Some(chosen.display_name.clone()),
                reused: false,
            })),
            Ok(HireOutcome::UseExisting {
                employee_id,
                employee_name,
                ..
            }) => Ok(Some(AutopilotHire {
                skill: String::new(),
                job_title: profile.title().to_string(),
                employee_id,
                employee_name,
                model: None,
                reused: true,
            })),
            Ok(HireOutcome::Denied { reason } | HireOutcome::NeedsApproval { reason }) => {
                tracing::info!(job = profile.title(), %reason, "autopilot could not hire");
                Err(reason)
            }
            Err(e) => Err(e.to_string()),
        }
    }

    /// Assign and start what can start in a project; finish the record when
    /// every task is closed. Returns what started and what did not, and why.
    async fn autopilot_advance(
        &self,
        project: ProjectId,
    ) -> CoreResult<(Vec<TaskId>, Vec<NotStarted>)> {
        let Some(record) = self.autopilot_record(project).await? else {
            return Ok((Vec::new(), Vec::new()));
        };
        if record.state != AutopilotState::Running || self.is_stopped() {
            return Ok((Vec::new(), Vec::new()));
        }
        let tasks = self.project_tasks(project).await?;
        if tasks.is_empty() && self.tasks.get_project(project).await.is_err() {
            // The project was deleted: there is nothing left to carry on.
            self.autopilot_update(project, None, |r| r.state = AutopilotState::Stopped)
                .await?;
            return Ok((Vec::new(), Vec::new()));
        }
        if !tasks.is_empty() && tasks.iter().all(|t| t.status.is_terminal()) {
            self.autopilot_finish(record, &tasks).await?;
            return Ok((Vec::new(), Vec::new()));
        }

        // Ready tasks nobody owns: the scheduler's choice, else the CEO.
        let unowned: Vec<TaskId> = tasks
            .iter()
            .filter(|t| t.status == TaskStatus::Ready && t.assignee.is_none())
            .map(|t| t.id)
            .collect();
        if !unowned.is_empty() {
            let owner_tasks = self.owner_tasks();
            let proposals = self
                .tasks
                .next_assignments(record.company_id, &self.staff, 100)
                .await?;
            let ceo = self
                .org
                .list_employees(record.company_id, false)
                .await?
                .into_iter()
                .find(|e| {
                    e.role_kind == RoleKind::Ceo && e.status != aai_org::EmploymentStatus::Suspended
                })
                .map(|e| e.id);
            for task in unowned {
                let to = proposals
                    .iter()
                    .find(|p| p.task == task)
                    .map(|p| p.employee)
                    .or(ceo);
                if let Some(to) = to
                    && let Err(e) = owner_tasks.assign(task, to).await
                {
                    tracing::warn!(task = %task, error = %e, "autopilot could not assign a ready task");
                }
            }
        }

        let mut started = Vec::new();
        let mut not_started = Vec::new();
        for t in self.project_tasks(project).await? {
            if started.len() >= STARTS_PER_PASS {
                break;
            }
            let can_start = matches!(t.status, TaskStatus::Ready | TaskStatus::Assigned)
                && t.assignee.is_some()
                && !record.started_tasks.contains(&t.id)
                && !self.is_task_running(t.id);
            if !can_start {
                continue;
            }
            match Box::pin(self.start_task_work(t.id)).await {
                Ok(_) => {
                    started.push(t.id);
                    let id = t.id;
                    self.autopilot_update(project, None, |r| {
                        if !r.started_tasks.contains(&id) {
                            r.started_tasks.push(id);
                        }
                    })
                    .await?;
                }
                Err(e) => {
                    tracing::debug!(task = %t.id, error = %e, "autopilot did not start a task yet");
                    not_started.push(NotStarted {
                        task_id: t.id,
                        title: t.title.clone(),
                        reason: e.to_string(),
                    });
                }
            }
        }
        Ok((started, not_started))
    }

    async fn autopilot_finish(
        &self,
        record: AutopilotRecord,
        tasks: &[aai_tasks::Task],
    ) -> CoreResult<()> {
        let failed = tasks
            .iter()
            .filter(|t| t.status == TaskStatus::Failed)
            .count();
        // Two workers ending at once both see the last task closed: only the
        // first one finishes the record and says so.
        let mut first = false;
        self.autopilot_update(record.project_id, None, |r| {
            if r.state == AutopilotState::Running {
                r.state = AutopilotState::Finished;
                r.finished_at = Some(aai_core::now());
                first = true;
            }
        })
        .await?;
        if !first {
            return Ok(());
        }
        let summary = if failed == 0 {
            format!(
                "Autopilot finished \"{}\": all {} tasks are done",
                record.goal,
                tasks.len()
            )
        } else {
            format!(
                "Autopilot finished \"{}\": {} of {} tasks failed",
                record.goal,
                failed,
                tasks.len()
            )
        };
        self.bus.publish(Event::new(
            EventKind::ProjectUpdated,
            summary.clone(),
            json!({
                "company_id": record.company_id,
                "project_id": record.project_id,
                "autopilot": "finished",
                "failed": failed,
            }),
        ));
        // In the bell as well, so the owner hears of it while away.
        let (kind, severity) = if failed == 0 {
            (NotificationKind::TaskCompleted, Severity::Success)
        } else {
            (NotificationKind::SystemNotice, Severity::Warning)
        };
        let note = NewNotification::new(kind, severity, summary)
            .body("Open the project to see what was done and what is left.")
            .entities(EntityRefs {
                company: Some(record.company_id),
                ..Default::default()
            })
            .dedupe_key(format!("autopilot:{}:finished", record.project_id));
        if let Err(e) = self.notifications.notify(note).await {
            tracing::warn!(project = %record.project_id, error = %e, "could not tell the owner that autopilot finished");
        }
        Ok(())
    }

    // ---- storage --------------------------------------------------------

    async fn project_tasks(&self, project: ProjectId) -> CoreResult<Vec<aai_tasks::Task>> {
        Ok(self
            .tasks
            .list_tasks(&TaskFilter {
                project: Some(project),
                ..Default::default()
            })
            .await?)
    }

    async fn autopilot_records(&self) -> CoreResult<Vec<AutopilotRecord>> {
        Ok(self
            .db
            .settings()
            .get::<Vec<AutopilotRecord>>(RECORDS_KEY)
            .await?
            .unwrap_or_default())
    }

    async fn autopilot_record(&self, project: ProjectId) -> CoreResult<Option<AutopilotRecord>> {
        Ok(self
            .autopilot_records()
            .await?
            .into_iter()
            .find(|r| r.project_id == project))
    }

    /// Change the record of `project` in one step: `insert` replaces it (or
    /// adds it), then `change` is applied to it. Nothing is written when
    /// there is no such record and nothing to insert.
    async fn autopilot_update(
        &self,
        project: ProjectId,
        insert: Option<AutopilotRecord>,
        change: impl FnOnce(&mut AutopilotRecord),
    ) -> CoreResult<()> {
        let _one_at_a_time = records_lock().lock().await;
        let mut all = self.autopilot_records().await?;
        if let Some(new) = insert {
            all.retain(|r| r.project_id != project);
            all.push(new);
        }
        let Some(record) = all.iter_mut().find(|r| r.project_id == project) else {
            return Ok(());
        };
        change(record);
        self.db.settings().set(RECORDS_KEY, &all).await?;
        Ok(())
    }
}
