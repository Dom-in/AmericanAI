//! "Own this result": the owner gives one employee a result to reach, with a
//! deadline, a spending limit, what it must ask about first, a check-in
//! rhythm, and the proof that counts as done.
//!
//! A job is a thin layer over what exists. The work is an ordinary task
//! (with subtasks the employee delegates), its proof of done is that task's
//! acceptance criteria and evidence, and "show me the plan first" is the
//! plan-first option on that task. Permissions, approvals, company budgets,
//! pauses and the emergency stop apply to it like to any other work.
//!
//! * Creating a job starts nothing. It may spend only after a person starts
//!   it, and then at most its own limit (see [`limits`]).
//! * A job grants nothing: "ask me first" only adds questions, and everything
//!   else stays as the employee's permissions already have it.
//! * Check-ins are read from the records. They make no model call, so they
//!   cost nothing and cannot claim more than the evidence shows.
//! * An employee working through a vendor's own app cannot own a job: those
//!   apps report no cost we can stop at, and ask for actions on their own.

mod checks;
mod limits;
mod store;
mod view;

pub use checks::OutcomePass;
pub(crate) use limits::{JobGrants, JobLimits};
pub(crate) use store::OutcomeStore;
pub use store::{CheckIn, CheckInKind, OutcomeFigures, OutcomeJob, OutcomeStatus};
pub use view::{CriterionProof, CriterionState, CriterionView, OutcomeView};

use crate::AppCore;
use aai_core::id::{CompanyId, EmployeeId};
use aai_core::{CoreError, CoreResult, Refusal, RefusalCode};
use aai_runtime::AgentStatus;
use aai_security::{Action, Actor, Resource, Role};
use aai_tasks::{NewTask, Task, TaskSpec, TaskStatus};
use aai_tools::GrantAction;
use aai_workforce::{LaunchWait, PlanFirstMode, PlanScope};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::time::Duration;

pub const RESULT_MAX_CHARS: usize = 200;
pub const DETAILS_MAX_CHARS: usize = 8_000;
pub const CRITERIA_MAX: usize = 15;
pub const CRITERION_MAX_CHARS: usize = 500;
/// The longest time between two check-ins: 30 days.
pub const CHECK_IN_MAX_HOURS: u32 = 720;
/// The highest limit a job can have, in dollars: a guard against typing errors.
pub const CAP_MAX_USD: i64 = 100_000;
const STOP_WAIT: Duration = Duration::from_secs(60);

/// A job as the owner describes it.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct NewOutcome {
    pub company_id: CompanyId,
    pub employee_id: EmployeeId,
    pub result: String,
    #[serde(default)]
    pub details: String,
    pub criteria: Vec<String>,
    #[serde(default)]
    pub plan_first: bool,
    pub limits: OutcomeLimits,
}

/// The limits of a job; the owner can change them at any time.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutcomeLimits {
    pub deadline: DateTime<Utc>,
    pub cap_micros: i64,
    #[serde(default)]
    pub must_ask: Vec<GrantAction>,
    #[serde(default)]
    pub check_in_hours: Option<u32>,
}

/// A started or continued job, and why work did not begin if it did not.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct OutcomeStart {
    pub job: OutcomeView,
    pub not_started: Option<String>,
}

fn required(what: &str, text: &str, max: usize) -> CoreResult<String> {
    let text = text.trim();
    if text.is_empty() || text.chars().count() > max {
        return Err(CoreError::Invalid(format!(
            "{what} must have between 1 and {max} characters"
        )));
    }
    Ok(text.to_string())
}

fn check_limits(l: &OutcomeLimits) -> CoreResult<()> {
    if l.cap_micros <= 0 || l.cap_micros > CAP_MAX_USD * 1_000_000 {
        return Err(CoreError::Invalid(format!(
            "the spending limit must be more than 0 and at most {CAP_MAX_USD} dollars"
        )));
    }
    if l.check_in_hours
        .is_some_and(|h| h == 0 || h > CHECK_IN_MAX_HOURS)
    {
        return Err(CoreError::Invalid(format!(
            "check-ins must be between 1 and {CHECK_IN_MAX_HOURS} hours apart"
        )));
    }
    if l.must_ask.contains(&GrantAction::Read) {
        return Err(CoreError::Invalid(
            "reading cannot be put on the list of things to ask about first".into(),
        ));
    }
    Ok(())
}

fn in_the_future(deadline: DateTime<Utc>) -> CoreResult<()> {
    if deadline <= aai_core::now() {
        return Err(CoreError::Invalid(
            "the deadline must be later than now".into(),
        ));
    }
    Ok(())
}

/// A job spends money, so the person deciding needs at least `role`.
/// Returns them as `user:<id>`.
fn person(actor: &Actor, role: Role, what: &str) -> CoreResult<String> {
    let human = actor.human().ok_or_else(|| {
        CoreError::PermissionDenied(format!("only a signed-in person can {what}"))
    })?;
    if human.role() < role {
        return Err(CoreError::PermissionDenied(format!(
            "your role does not allow you to {what}"
        )));
    }
    Ok(format!("user:{}", human.user_id()))
}

/// Whether `new` lets the employee do or spend more than `old`.
fn loosens(old: &OutcomeJob, new: &OutcomeLimits) -> bool {
    new.cap_micros > old.cap_micros || old.must_ask.iter().any(|a| !new.must_ask.contains(a))
}

impl AppCore {
    pub(crate) fn outcome_store(&self) -> OutcomeStore {
        OutcomeStore::new(self.db.pool().clone())
    }

    /// Write a job down. Nothing starts and nothing is spent until a person
    /// starts it ([`Self::outcome_job_start`]).
    pub async fn outcome_job_create(
        &self,
        actor: &Actor,
        new: NewOutcome,
    ) -> CoreResult<OutcomeView> {
        let who = person(actor, Role::Manager, "give an employee a job to own")?;
        check_limits(&new.limits)?;
        in_the_future(new.limits.deadline)?;
        let details = new.details.trim().to_string();
        if details.chars().count() > DETAILS_MAX_CHARS {
            return Err(CoreError::Invalid(format!(
                "the details may have at most {DETAILS_MAX_CHARS} characters"
            )));
        }
        let criteria = new
            .criteria
            .iter()
            .filter(|c| !c.trim().is_empty())
            .map(|c| required("each line of proof", c, CRITERION_MAX_CHARS))
            .collect::<CoreResult<Vec<_>>>()?;
        if criteria.is_empty() || criteria.len() > CRITERIA_MAX {
            return Err(CoreError::Invalid(format!(
                "say how you will know it is done: between 1 and {CRITERIA_MAX} lines"
            )));
        }
        self.outcome_employee(new.company_id, new.employee_id)
            .await?;
        let job = OutcomeJob {
            id: uuid::Uuid::now_v7().to_string(),
            company_id: new.company_id,
            employee_id: new.employee_id,
            result: required("the result", &new.result, RESULT_MAX_CHARS)?,
            details,
            criteria,
            deadline: new.limits.deadline,
            cap_micros: new.limits.cap_micros,
            must_ask: new.limits.must_ask,
            check_in_hours: new.limits.check_in_hours,
            plan_first: new.plan_first,
            status: OutcomeStatus::Draft,
            task_id: None,
            next_check_in_at: None,
            deadline_noted_at: None,
            limit_hit: None,
            created_at: aai_core::now(),
            started_at: None,
            ended_at: None,
        };
        self.audit_outcome(actor, Action::TaskCreate, &job, "create", None)
            .await?;
        self.outcome_store().insert(&job, &who).await?;
        self.outcome_by_id(&job.id).await
    }

    /// Start a job: create its task for the employee and begin work.
    pub async fn outcome_job_start(&self, actor: &Actor, id: &str) -> CoreResult<OutcomeStart> {
        // One start at a time, so two clicks cannot create two tasks.
        static STARTING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
        let who = person(actor, Role::Manager, "start a job")?;
        self.ensure_running()?;
        let _one = STARTING.lock().await;
        let job = self.outcome_store().get(id).await?;
        if job.status != OutcomeStatus::Draft {
            return Err(CoreError::Conflict("this job was already started".into()));
        }
        in_the_future(job.deadline)?;
        self.outcome_employee(job.company_id, job.employee_id)
            .await?;
        self.audit_outcome(actor, Action::TaskCreate, &job, "start", None)
            .await?;
        let mut new = NewTask::new(job.company_id, job.result.clone());
        new.description = job.details.clone();
        new.deadline = Some(job.deadline);
        new.status = Some(TaskStatus::Ready);
        new.spec = TaskSpec {
            acceptance_criteria: job.criteria.clone(),
            budget_usd: Some(job.cap_micros as f64 / 1_000_000.0),
            ..TaskSpec::default()
        };
        let tasks = self.owner_tasks();
        let task = tasks.create_task(new).await?.id;
        // The limits hold from the moment the task is the job's, before
        // anyone is assigned to it.
        self.outcome_store()
            .started(id, task, aai_core::now())
            .await?;
        if job.plan_first {
            self.plan_first
                .store()
                .set_mode(PlanScope::Task(task), Some(PlanFirstMode::Always), &who)
                .await?;
        }
        tasks.assign(task, job.employee_id).await?;
        let not_started = self
            .start_task_work(task)
            .await
            .err()
            .map(|e| e.to_string());
        Ok(OutcomeStart {
            job: self.outcome_by_id(id).await?,
            not_started,
        })
    }

    /// Hold a job: work in progress stops after its current step, and
    /// nothing of it starts or calls a model until it continues.
    pub async fn outcome_job_pause(&self, actor: &Actor, id: &str) -> CoreResult<OutcomeView> {
        let job = self.outcome_store().get(id).await?;
        self.audit_outcome(actor, Action::TaskUpdate, &job, "pause", None)
            .await?;
        self.move_outcome(&job, &[OutcomeStatus::Active], OutcomeStatus::Paused)
            .await?;
        self.halt_outcome(&job).await?;
        self.outcome_by_id(id).await
    }

    /// Continue a paused job, or try again when its work is not running.
    pub async fn outcome_job_resume(&self, actor: &Actor, id: &str) -> CoreResult<OutcomeStart> {
        person(actor, Role::Manager, "continue a job")?;
        self.ensure_running()?;
        let job = self.outcome_store().get(id).await?;
        self.audit_outcome(actor, Action::TaskUpdate, &job, "resume", None)
            .await?;
        self.move_outcome(
            &job,
            &[OutcomeStatus::Active, OutcomeStatus::Paused],
            OutcomeStatus::Active,
        )
        .await?;
        let not_started = self.continue_outcome(&job).await?;
        Ok(OutcomeStart {
            job: self.outcome_by_id(id).await?,
            not_started,
        })
    }

    /// End a job for good. Its open tasks are cancelled; what was made stays.
    pub async fn outcome_job_stop(&self, actor: &Actor, id: &str) -> CoreResult<OutcomeView> {
        let job = self.outcome_store().get(id).await?;
        self.audit_outcome(actor, Action::TaskCancel, &job, "stop", None)
            .await?;
        self.move_outcome(
            &job,
            &[
                OutcomeStatus::Draft,
                OutcomeStatus::Active,
                OutcomeStatus::Paused,
            ],
            OutcomeStatus::Stopped,
        )
        .await?;
        self.halt_outcome(&job).await?;
        if let Some(task) = job.task_id
            && !self.tasks.get_task(task).await?.status.is_terminal()
        {
            self.owner_tasks()
                .cancel(task, "The owner stopped this job")
                .await?;
        }
        self.outcome_by_id(id).await
    }

    /// Change a job's limits. Raising the spending limit or taking something
    /// off the "ask me first" list is the owner's alone.
    pub async fn outcome_job_limits(
        &self,
        actor: &Actor,
        id: &str,
        limits: OutcomeLimits,
    ) -> CoreResult<OutcomeStart> {
        check_limits(&limits)?;
        let job = self.outcome_store().get(id).await?;
        if matches!(job.status, OutcomeStatus::Done | OutcomeStatus::Stopped) {
            return Err(CoreError::Conflict("this job has ended".into()));
        }
        if limits.deadline != job.deadline {
            in_the_future(limits.deadline)?;
        }
        if loosens(&job, &limits) {
            person(
                actor,
                Role::Owner,
                "raise a job's spending limit or take something off its \"ask me first\" list",
            )?;
        } else {
            person(actor, Role::Manager, "change a job's limits")?;
        }
        self.audit_outcome(actor, Action::TaskUpdate, &job, "limits", Some(&limits))
            .await?;
        let was_held = job.limit_hit.is_some();
        let changed = OutcomeJob {
            deadline: limits.deadline,
            cap_micros: limits.cap_micros,
            must_ask: limits.must_ask,
            check_in_hours: limits.check_in_hours,
            ..job
        };
        self.outcome_store()
            .set_limits(&changed, aai_core::now())
            .await?;
        // Work the old limit stopped goes on by itself.
        let go_on = was_held && changed.status == OutcomeStatus::Active && !self.is_stopped();
        let not_started = if go_on {
            self.continue_outcome(&changed).await?
        } else {
            None
        };
        Ok(OutcomeStart {
            job: self.outcome_by_id(id).await?,
            not_started,
        })
    }

    /// The pick-up check: work of a job starts only while the job runs, and
    /// never through a vendor's own app.
    pub(crate) async fn admit_outcome(&self, task: &Task, assignee: EmployeeId) -> CoreResult<()> {
        let Some(job) = self.outcome_store().of_task(task.id).await? else {
            return Ok(());
        };
        if job.status != OutcomeStatus::Active {
            return Err(Refusal::new(
                RefusalCode::ResultOnHold,
                format!(
                    "the job \"{}\" is {}; continue it first",
                    job.result,
                    job.status.as_str()
                ),
            )
            .fact("result", job.result)
            .about("task", task.id)
            .into());
        }
        self.refuse_vendor_app(assignee).await
    }

    async fn refuse_vendor_app(&self, employee: EmployeeId) -> CoreResult<()> {
        match self.ext_agent_staffing(employee).await? {
            Some(app) => Err(Refusal::new(
                RefusalCode::ResultNeedsModel,
                format!(
                    "this employee works through {app}, which cannot be held to a job's spending limit; \
                     choose an employee who uses a connected model"
                ),
            )
            .fact("app", app)
            .about("employee", employee)
            .into()),
            None => Ok(()),
        }
    }

    /// The employee a job is given to: of this company, still employed, and
    /// working in a way the limits can hold.
    async fn outcome_employee(&self, company: CompanyId, employee: EmployeeId) -> CoreResult<()> {
        self.org.get_company(company).await?;
        let staff = self.org.list_employees(company, false).await?;
        if !staff.iter().any(|e| e.id == employee) {
            return Err(CoreError::not_found("employee", employee));
        }
        self.refuse_vendor_app(employee).await
    }

    async fn move_outcome(
        &self,
        job: &OutcomeJob,
        from: &[OutcomeStatus],
        to: OutcomeStatus,
    ) -> CoreResult<()> {
        let store = self.outcome_store();
        if store.set_status(&job.id, from, to, aai_core::now()).await? {
            return Ok(());
        }
        Err(CoreError::Conflict(format!(
            "this job is {} now",
            store.get(&job.id).await?.status.as_str()
        )))
    }

    /// Stop everyone working on the job. The job's status is already
    /// changed, so nothing new can start meanwhile.
    async fn halt_outcome(&self, job: &OutcomeJob) -> CoreResult<()> {
        let Some(root) = job.task_id else {
            return Ok(());
        };
        let mut first = None;
        for task in self.outcome_store().tree(root).await? {
            if let Err(e) = self.stop_task_work(task, STOP_WAIT).await {
                first.get_or_insert(e);
            }
        }
        first.map_or(Ok(()), Err)
    }

    /// Start the job's unfinished work again; why it did not start, if so.
    async fn continue_outcome(&self, job: &OutcomeJob) -> CoreResult<Option<String>> {
        let Some(root) = job.task_id else {
            return Ok(None);
        };
        let mut problem = None;
        let mut started = false;
        for id in self.outcome_store().tree(root).await? {
            let task = self.tasks.get_task(id).await?;
            let unfinished = matches!(
                task.status,
                TaskStatus::Assigned | TaskStatus::InProgress | TaskStatus::Waiting
            );
            if task.assignee.is_none() || !unfinished || self.is_task_running(id) {
                continue;
            }
            if let Some(run) = self.dispatcher.open_run(id).await?
                && run.status == AgentStatus::WaitingForApproval
                && self.dispatcher.launch_wait(&run).await? == LaunchWait::Unanswered
            {
                problem.get_or_insert_with(|| "it waits for your approval".to_string());
                continue;
            }
            match self.start_task_work(id).await {
                Ok(_) => started = true,
                Err(e) => {
                    problem.get_or_insert_with(|| e.to_string());
                }
            }
        }
        Ok(problem.filter(|_| !started))
    }

    async fn audit_outcome(
        &self,
        actor: &Actor,
        action: Action,
        job: &OutcomeJob,
        step: &str,
        after: Option<&OutcomeLimits>,
    ) -> CoreResult<()> {
        self.security
            .require_and_record(
                actor,
                action,
                &Resource::Task {
                    company: job.company_id,
                    task: job.task_id,
                },
                json!({
                    "own_result": step, "job": job.id, "employee": job.employee_id, "result": job.result,
                    "cap_micros": job.cap_micros, "deadline": job.deadline, "must_ask": job.must_ask,
                    "after": after,
                }),
            )
            .await?;
        Ok(())
    }
}
