//! Read models for the desktop UI, assembled from stored records.
//!
//! Nothing here is estimated or invented: every field is read from the
//! organisation, the task engine, the run store, the tool audit log or the
//! work layer's live state. A value that is not known is `None`.

use crate::AppCore;
use crate::left_assignee::LeftAssignee;
use crate::work::{ActiveWork, RecoveryReport, WorkError};
use aai_core::id::{CompanyId, EmployeeId, RunId, TaskId};
use aai_core::{ApprovalPolicy, CoreError, CoreResult};
use aai_gateway::Message;
use aai_memory::knowledge::{Sources, Work};
use aai_org::{Company, CompanyStats, Department, Employee, EmployeeSummary, OrgChart};
use aai_runtime::{AgentStatus, HandoverReport, ModelRef, ProgressNotes, Run, ToolExecution};
use aai_security::{Action, Actor};
use aai_tasks::{
    CompanyTaskStats, EmployeeWorkload, Priority, StatusReason, Task, TaskDetail, TaskFilter,
    TaskStatus, TimelineEntry,
};
use aai_tools::{ApprovalRequest, ApprovalStatus, AuditRecord};
use chrono::{DateTime, Utc};
use serde::Serialize;
use std::collections::HashMap;

/// One run, without its transcript.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RunSummary {
    pub id: RunId,
    pub employee_id: EmployeeId,
    pub employee_name: String,
    pub employee_title: String,
    pub company_id: Option<CompanyId>,
    pub task_id: Option<TaskId>,
    /// `None` when the run has no task or the task no longer exists.
    pub task_title: Option<String>,
    pub status: AgentStatus,
    /// Why the run is waiting, paused, blocked or failed.
    pub status_reason: Option<String>,
    /// The model serving the run right now; `None` when none is selected.
    pub current_model: Option<ModelRef>,
    pub steps: u32,
    pub model_switches: u32,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub last_completed_action: Option<String>,
    pub next_action: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub finished_at: Option<DateTime<Utc>>,
    /// A background worker is driving this run right now.
    pub executing: bool,
    pub stop_requested: bool,
    /// The question to the owner the run waits for, if it asked one (its text
    /// is in `status_reason`; see `questions`).
    pub question_id: Option<String>,
}

/// A task as shown in lists outside its own company context.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TaskBrief {
    pub id: TaskId,
    pub title: String,
    pub status: TaskStatus,
    pub priority: Priority,
    pub status_reason: Option<StatusReason>,
    pub company_id: CompanyId,
    pub company_name: String,
    pub assignee_id: Option<EmployeeId>,
    pub assignee_name: Option<String>,
    pub updated_at: DateTime<Utc>,
    pub criteria: usize,
    pub executing: bool,
}

/// A held tool call with everything the owner needs to decide.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ApprovalView {
    pub request: ApprovalRequest,
    pub employee_name: Option<String>,
    pub employee_title: Option<String>,
    pub task_title: Option<String>,
    pub company_name: Option<String>,
    /// The company's approval policy at the time of reading: the rule that held the call.
    pub policy: Option<ApprovalPolicy>,
    /// Set when the employee is retired or suspended: it can only be denied.
    pub left: Option<LeftAssignee>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CompanyOverview {
    pub company: Company,
    pub stats: CompanyStats,
    pub task_stats: CompanyTaskStats,
    /// Runs that are executing or mid-work, newest first.
    pub working: Vec<RunSummary>,
    /// Runs waiting for a model.
    pub waiting_runs: Vec<RunSummary>,
    pub pending_approvals: usize,
    pub blocked_tasks: Vec<TaskBrief>,
    pub reviewing_tasks: Vec<TaskBrief>,
}

/// Home: what needs the owner first, then what is in progress, across companies.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Briefing {
    pub companies: Vec<CompanyBrief>,
    pub pending_approvals: Vec<ApprovalView>,
    pub reviewing_tasks: Vec<TaskBrief>,
    pub blocked_tasks: Vec<TaskBrief>,
    pub failed_tasks: Vec<TaskBrief>,
    pub waiting_runs: Vec<RunSummary>,
    pub working: Vec<RunSummary>,
    pub work_errors: Vec<WorkError>,
    pub recovery: Option<RecoveryReport>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CompanyBrief {
    pub id: CompanyId,
    pub name: String,
    pub headcount: usize,
    pub open_tasks: usize,
}

/// Counts for the status bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct WorkCounts {
    /// Employees with a background worker right now.
    pub working: usize,
    pub pending_approvals: usize,
    pub reviewing_tasks: usize,
    pub blocked_tasks: usize,
    pub waiting_runs: usize,
}

/// One employee with what they are doing.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct EmployeeRow {
    pub employee: Employee,
    pub department_name: Option<String>,
    pub manager_name: Option<String>,
    /// The employee's unfinished run, if any.
    pub run: Option<RunSummary>,
    /// Tasks assigned to them that are not finished.
    pub open_tasks: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct OrgView {
    pub chart: OrgChart,
    pub departments: Vec<Department>,
    /// Hiring order. Retired employees are included only on request.
    pub employees: Vec<EmployeeRow>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct EmployeeProfileView {
    pub employee: Employee,
    pub company_name: String,
    pub department: Option<Department>,
    /// From the top of the company down to the employee's manager.
    pub chain_of_command: Vec<EmployeeSummary>,
    pub direct_reports: Vec<EmployeeSummary>,
    /// Tool grants in force now: the employee's own, limited by company policy.
    pub effective_tools: Vec<String>,
    /// When this employee asks the owner: the company's policy, or the
    /// employee's own if that is stricter.
    pub approval_policy: ApprovalPolicy,
    pub company_approval_policy: ApprovalPolicy,
    /// The exact registry permissions those grants translate to.
    pub permissions: Vec<String>,
    /// Grants with no registered tool behind them: they change nothing yet.
    pub unbacked_tools: Vec<String>,
    pub workload: Option<EmployeeWorkload>,
    pub current_run: Option<RunSummary>,
    pub open_tasks: Vec<TaskBrief>,
    pub recent_runs: Vec<RunSummary>,
    pub handovers: Vec<HandoverReport>,
    pub recent_tool_calls: Vec<AuditRecord>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TaskView {
    pub detail: TaskDetail,
    pub company_name: String,
    pub assignee: Option<EmployeeSummary>,
    pub timeline: Vec<TimelineEntry>,
    /// Every run on this task, oldest first.
    pub runs: Vec<RunSummary>,
    /// Tool calls made for this task, across its runs, oldest first.
    pub tool_calls: Vec<AuditRecord>,
    /// Approval requests raised for this task, oldest first.
    pub approvals: Vec<ApprovalRequest>,
    pub executing: bool,
    pub last_error: Option<WorkError>,
    /// The open task's employee is retired or suspended: it does not start
    /// until someone else has it or they are brought back.
    pub left_assignee: Option<LeftAssignee>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RunDetail {
    pub run: RunSummary,
    pub objective: String,
    pub notes: ProgressNotes,
    pub result: Option<String>,
    /// The persisted transcript, in order.
    pub transcript: Vec<Message>,
    pub executions: Vec<ToolExecution>,
    pub handovers: Vec<HandoverReport>,
    pub tool_calls: Vec<AuditRecord>,
    /// The repository instruction files given to the run as project notes.
    pub project_notes: Option<aai_workforce::RunProjectNotes>,
    /// Tokens, time and cost per step, as recorded.
    pub trace: crate::run_trace::RunTrace,
    /// Steps whose answer stopped at its output limit.
    pub cut_offs: Vec<aai_runtime::CutOff>,
    /// Knowledge Base documents the app gave the employee for this work.
    pub sources: Sources,
}

const WORKING: &[AgentStatus] = &[
    AgentStatus::Planning,
    AgentStatus::Researching,
    AgentStatus::Working,
    AgentStatus::Coding,
    AgentStatus::Testing,
    AgentStatus::Reviewing,
    AgentStatus::SwitchingModel,
    AgentStatus::Recovering,
];

fn summarize(
    run: &Run,
    titles: &HashMap<TaskId, String>,
    running: &HashMap<TaskId, ActiveWork>,
) -> RunSummary {
    let active = run
        .task_id
        .and_then(|t| running.get(&t))
        .filter(|_| !run.status.is_terminal());
    RunSummary {
        id: run.id,
        employee_id: run.employee_id,
        employee_name: run.state.identity.name.clone(),
        employee_title: run.state.identity.title.clone(),
        company_id: run.company_id,
        task_id: run.task_id,
        task_title: run.task_id.and_then(|t| titles.get(&t).cloned()),
        status: run.status,
        status_reason: run.state.status_reason.clone(),
        current_model: run.state.current_model.clone(),
        steps: run.state.steps,
        model_switches: run.state.model_switches,
        input_tokens: run.state.input_tokens,
        output_tokens: run.state.output_tokens,
        last_completed_action: run.state.last_completed_action.clone(),
        next_action: run.state.notes.next_action.clone(),
        created_at: run.created_at,
        updated_at: run.updated_at,
        finished_at: run.finished_at,
        executing: active.is_some(),
        stop_requested: active.is_some_and(|w| w.stop_requested),
        question_id: run
            .state
            .awaiting_approval
            .as_ref()
            .and_then(|a| a.approval_id.strip_prefix(aai_workforce::QUESTION_PREFIX))
            .map(str::to_string),
    }
}

/// Everything the list views need to know about tasks and people, read once.
struct Lookup {
    companies: HashMap<CompanyId, Company>,
    /// Tasks that are not completed or cancelled. Finished ones pile up for
    /// as long as a company exists and no list view shows them in full.
    tasks: HashMap<TaskId, Task>,
    /// Titles of every task, finished ones included: old runs and approvals name them.
    titles: HashMap<TaskId, String>,
    employees: HashMap<EmployeeId, Employee>,
    running: HashMap<TaskId, ActiveWork>,
}

impl Lookup {
    fn brief(&self, t: &Task) -> TaskBrief {
        TaskBrief {
            id: t.id,
            title: t.title.clone(),
            status: t.status,
            priority: t.priority,
            status_reason: t.status_reason.clone(),
            company_id: t.company,
            company_name: self
                .companies
                .get(&t.company)
                .map(|c| c.name.clone())
                .unwrap_or_default(),
            assignee_id: t.assignee,
            assignee_name: t
                .assignee
                .and_then(|e| self.employees.get(&e))
                .map(|e| e.name.clone()),
            updated_at: t.updated_at,
            criteria: t.spec.acceptance_criteria.len(),
            executing: self.running.contains_key(&t.id),
        }
    }

    fn briefs(&self, status: TaskStatus, company: Option<CompanyId>) -> Vec<TaskBrief> {
        let mut out: Vec<TaskBrief> = self
            .tasks
            .values()
            .filter(|t| t.status == status && company.is_none_or(|c| t.company == c))
            .map(|t| self.brief(t))
            .collect();
        out.sort_by(|a, b| {
            b.priority
                .cmp(&a.priority)
                .then(a.updated_at.cmp(&b.updated_at))
        });
        out
    }

    fn summary(&self, run: &Run) -> RunSummary {
        summarize(run, &self.titles, &self.running)
    }

    fn approval(&self, request: ApprovalRequest) -> ApprovalView {
        let employee = self.employees.get(&request.employee_id);
        let company = request.company_id.and_then(|c| self.companies.get(&c));
        ApprovalView {
            employee_name: employee.map(|e| e.name.clone()),
            employee_title: employee.map(|e| e.title.clone()),
            left: employee.and_then(LeftAssignee::of),
            task_title: request.task_id.and_then(|t| self.titles.get(&t).cloned()),
            company_name: company.map(|c| c.name.clone()),
            policy: company.map(|c| {
                let own = employee.and_then(|e| e.profile.approval_policy);
                own.map_or(c.policy.approval_policy, |own| {
                    c.policy.approval_policy.stricter(own)
                })
            }),
            request,
        }
    }
}

impl AppCore {
    fn running_map(&self) -> HashMap<TaskId, ActiveWork> {
        self.work_running()
            .into_iter()
            .map(|w| (w.task_id, w))
            .collect()
    }

    async fn lookup(&self, only: Option<CompanyId>) -> CoreResult<Lookup> {
        let unfinished: Vec<TaskStatus> = TaskStatus::ALL
            .into_iter()
            .filter(|s| !s.is_terminal())
            .collect();
        let mut companies = HashMap::new();
        let mut tasks = HashMap::new();
        let mut titles = HashMap::new();
        let mut employees = HashMap::new();
        for company in self.org.list_companies().await? {
            if only.is_some_and(|c| c != company.id) {
                continue;
            }
            let filter = TaskFilter {
                statuses: unfinished.clone(),
                ..TaskFilter::company(company.id)
            };
            for t in self.tasks.list_tasks(&filter).await? {
                tasks.insert(t.id, t);
            }
            titles.extend(self.tasks.task_titles(company.id).await?);
            for e in self.org.list_employees(company.id, true).await? {
                employees.insert(e.id, e);
            }
            companies.insert(company.id, company);
        }
        Ok(Lookup {
            companies,
            tasks,
            titles,
            employees,
            running: self.running_map(),
        })
    }

    async fn runs_in(
        &self,
        statuses: &[AgentStatus],
        look: &Lookup,
        company: Option<CompanyId>,
    ) -> CoreResult<Vec<RunSummary>> {
        let mut out: Vec<RunSummary> = self
            .engine
            .store()
            .list_by_statuses(statuses)
            .await?
            .iter()
            .filter(|r| company.is_none_or(|c| r.company_id == Some(c)))
            .map(|r| look.summary(r))
            .collect();
        out.sort_by_key(|r| std::cmp::Reverse(r.updated_at));
        Ok(out)
    }

    /// Runs that are being driven now or were mid-work when last persisted.
    async fn working_runs(
        &self,
        look: &Lookup,
        company: Option<CompanyId>,
    ) -> CoreResult<Vec<RunSummary>> {
        let mut out = self.runs_in(WORKING, look, company).await?;
        // A worker that has just been registered may not have moved its run out
        // of a resting status yet; include it so the list matches the counts.
        for work in look
            .running
            .values()
            .filter(|w| company.is_none_or(|c| w.company_id == c))
        {
            if out.iter().any(|r| r.task_id == Some(work.task_id)) {
                continue;
            }
            if let Some(run) = self.dispatcher.open_run(work.task_id).await? {
                out.push(look.summary(&run));
            }
        }
        Ok(out)
    }

    /// Tasks waiting for a review. Work that was accepted already and only
    /// waits for its merge is left out (see `merged_done`).
    async fn reviewing_briefs(
        &self,
        look: &Lookup,
        company: Option<CompanyId>,
    ) -> CoreResult<Vec<TaskBrief>> {
        let accepted = self.accepted_awaiting_merge(company).await?;
        let mut briefs = look.briefs(TaskStatus::Reviewing, company);
        briefs.retain(|b| !accepted.contains(&b.id));
        Ok(briefs)
    }

    pub async fn company_overview(&self, company: CompanyId) -> CoreResult<CompanyOverview> {
        let look = self.lookup(Some(company)).await?;
        let record = look
            .companies
            .get(&company)
            .cloned()
            .ok_or_else(|| CoreError::not_found("company", company))?;
        Ok(CompanyOverview {
            stats: self.org.company_stats(company).await?,
            task_stats: self.tasks.company_task_stats(company).await?,
            working: self.working_runs(&look, Some(company)).await?,
            waiting_runs: self
                .runs_in(&[AgentStatus::WaitingForResources], &look, Some(company))
                .await?,
            pending_approvals: self
                .tools
                .approvals()
                .list_pending(Some(company))
                .await?
                .len()
                + self.launch_questions(Some(company)).await?,
            blocked_tasks: look.briefs(TaskStatus::Blocked, Some(company)),
            reviewing_tasks: self.reviewing_briefs(&look, Some(company)).await?,
            company: record,
        })
    }

    /// Tasks completed at or after `since` (the Today panel passes local
    /// midnight), newest first, from the recorded completion time.
    pub async fn tasks_completed_since(&self, since: DateTime<Utc>) -> CoreResult<Vec<TaskBrief>> {
        let look = self.lookup(None).await?;
        let done = self.tasks.completed_since(since).await?;
        Ok(done.iter().map(|t| look.brief(t)).collect())
    }

    pub async fn briefing(&self) -> CoreResult<Briefing> {
        let look = self.lookup(None).await?;
        let mut companies: Vec<CompanyBrief> = look
            .companies
            .values()
            .map(|c| CompanyBrief {
                id: c.id,
                name: c.name.clone(),
                headcount: look
                    .employees
                    .values()
                    .filter(|e| e.company_id == c.id && e.is_employed())
                    .count(),
                open_tasks: look
                    .tasks
                    .values()
                    .filter(|t| t.company == c.id && !t.status.is_terminal())
                    .count(),
            })
            .collect();
        companies.sort_by(|a, b| a.name.cmp(&b.name));
        let pending = self.tools.approvals().list_pending(None).await?;
        Ok(Briefing {
            companies,
            pending_approvals: pending.into_iter().map(|r| look.approval(r)).collect(),
            reviewing_tasks: self.reviewing_briefs(&look, None).await?,
            blocked_tasks: look.briefs(TaskStatus::Blocked, None),
            failed_tasks: look.briefs(TaskStatus::Failed, None),
            waiting_runs: self
                .runs_in(&[AgentStatus::WaitingForResources], &look, None)
                .await?,
            working: self.working_runs(&look, None).await?,
            work_errors: self.work_errors(),
            recovery: self.recovery_report(),
        })
    }

    pub async fn work_counts(&self) -> CoreResult<WorkCounts> {
        // Read after every event for the status bar: counted in SQL.
        let tasks = self.tasks.status_counts().await?;
        let count = |s: TaskStatus| tasks.get(&s).copied().unwrap_or(0);
        let accepted = self.accepted_awaiting_merge(None).await?.len();
        Ok(WorkCounts {
            working: self.running_map().len(),
            pending_approvals: self.tools.approvals().list_pending(None).await?.len()
                + self.launch_questions(None).await?,
            // Accepted work that only waits for its merge needs no review.
            reviewing_tasks: count(TaskStatus::Reviewing).saturating_sub(accepted),
            blocked_tasks: count(TaskStatus::Blocked),
            waiting_runs: self.engine.waiting_for_resources().await?.len(),
        })
    }

    /// Held tool calls awaiting the owner, oldest first.
    pub async fn approvals_pending(
        &self,
        company: Option<CompanyId>,
    ) -> CoreResult<Vec<ApprovalView>> {
        let look = self.lookup(company).await?;
        Ok(self
            .tools
            .approvals()
            .list_pending(company)
            .await?
            .into_iter()
            .map(|r| look.approval(r))
            .collect())
    }

    /// Decided requests, most recent decision first.
    pub async fn approvals_decided(
        &self,
        company: Option<CompanyId>,
        limit: usize,
    ) -> CoreResult<Vec<ApprovalView>> {
        let look = self.lookup(company).await?;
        let mut all: Vec<ApprovalRequest> = self
            .tools
            .approvals()
            .list(None, company, 1000)
            .await?
            .into_iter()
            .filter(|r| r.status != ApprovalStatus::Pending)
            .collect();
        all.sort_by_key(|r| std::cmp::Reverse(r.decided_at));
        all.truncate(limit);
        Ok(all.into_iter().map(|r| look.approval(r)).collect())
    }

    /// Tasks awaiting the owner's review, with their criteria and evidence.
    pub async fn reviews_pending(&self, company: Option<CompanyId>) -> CoreResult<Vec<TaskView>> {
        let look = self.lookup(company).await?;
        let mut out = Vec::new();
        for brief in self.reviewing_briefs(&look, company).await? {
            out.push(self.task_view(brief.id).await?);
        }
        Ok(out)
    }

    /// The organisation: chart, departments and every employee with their current activity.
    pub async fn org_view(&self, company: CompanyId, include_retired: bool) -> CoreResult<OrgView> {
        let look = self.lookup(Some(company)).await?;
        let chart = self.org.org_chart(company).await?;
        let departments = self.org.list_departments(company).await?;
        let department_names: HashMap<_, _> =
            departments.iter().map(|d| (d.id, d.name.clone())).collect();
        let open_runs = self.open_runs_by_employee(&look, Some(company)).await?;
        let employees = self
            .org
            .list_employees(company, include_retired)
            .await?
            .into_iter()
            .map(|e| EmployeeRow {
                department_name: e
                    .department_id
                    .and_then(|d| department_names.get(&d).cloned()),
                manager_name: e
                    .manager_id
                    .and_then(|m| look.employees.get(&m))
                    .map(|m| m.name.clone()),
                run: open_runs.get(&e.id).cloned(),
                open_tasks: look
                    .tasks
                    .values()
                    .filter(|t| t.assignee == Some(e.id) && !t.status.is_terminal())
                    .count(),
                employee: e,
            })
            .collect();
        Ok(OrgView {
            chart,
            departments,
            employees,
        })
    }

    /// Each employee's most recent unfinished run.
    async fn open_runs_by_employee(
        &self,
        look: &Lookup,
        company: Option<CompanyId>,
    ) -> CoreResult<HashMap<EmployeeId, RunSummary>> {
        const OPEN: &[AgentStatus] = &[
            AgentStatus::Idle,
            AgentStatus::Available,
            AgentStatus::Planning,
            AgentStatus::Researching,
            AgentStatus::Working,
            AgentStatus::Coding,
            AgentStatus::Testing,
            AgentStatus::Reviewing,
            AgentStatus::WaitingForAgent,
            AgentStatus::WaitingForResources,
            AgentStatus::WaitingForApproval,
            AgentStatus::Paused,
            AgentStatus::SwitchingModel,
            AgentStatus::Recovering,
            AgentStatus::Blocked,
        ];
        let mut out: HashMap<EmployeeId, RunSummary> = HashMap::new();
        // Oldest first, so a later run replaces an earlier one.
        for run in self.engine.store().list_by_statuses(OPEN).await? {
            if company.is_none_or(|c| run.company_id == Some(c)) {
                out.insert(run.employee_id, look.summary(&run));
            }
        }
        Ok(out)
    }

    /// Every unfinished run plus the most recently finished ones, for the Agents screen.
    pub async fn agent_runs(
        &self,
        company: Option<CompanyId>,
        recent_finished: usize,
    ) -> CoreResult<Vec<RunSummary>> {
        let look = self.lookup(company).await?;
        let mut out: Vec<RunSummary> = self.open_runs_all(&look, company).await?;
        let finished = self.engine.store().recent(500).await?;
        out.extend(
            finished
                .iter()
                .filter(|r| {
                    r.status.is_terminal() && company.is_none_or(|c| r.company_id == Some(c))
                })
                .take(recent_finished)
                .map(|r| look.summary(r)),
        );
        Ok(out)
    }

    async fn open_runs_all(
        &self,
        look: &Lookup,
        company: Option<CompanyId>,
    ) -> CoreResult<Vec<RunSummary>> {
        let mut out: Vec<RunSummary> = self
            .engine
            .store()
            .recent(500)
            .await?
            .iter()
            .filter(|r| !r.status.is_terminal() && company.is_none_or(|c| r.company_id == Some(c)))
            .map(|r| look.summary(r))
            .collect();
        out.sort_by(|a, b| {
            b.executing
                .cmp(&a.executing)
                .then(b.updated_at.cmp(&a.updated_at))
        });
        Ok(out)
    }

    pub async fn employee_profile(&self, id: EmployeeId) -> CoreResult<EmployeeProfileView> {
        let employee = self.org.get_employee(id).await?;
        let look = self.lookup(Some(employee.company_id)).await?;
        let company = look
            .companies
            .get(&employee.company_id)
            .ok_or_else(|| CoreError::not_found("company", employee.company_id))?;
        let department = match employee.department_id {
            Some(d) => Some(self.org.get_department(d).await?),
            None => None,
        };
        let effective_tools = self.org.effective_tools(id).await?;
        let permissions = aai_workforce::permissions_for(&effective_tools)
            .iter()
            .map(str::to_string)
            .collect();
        let unbacked_tools = aai_workforce::unbacked_tools_in(&self.tools, &effective_tools);
        let runs = self.engine.store().list_for_employee(id, 20).await?;
        let mut open_tasks: Vec<TaskBrief> = look
            .tasks
            .values()
            .filter(|t| t.assignee == Some(id) && !t.status.is_terminal())
            .map(|t| look.brief(t))
            .collect();
        open_tasks.sort_by(|a, b| {
            b.priority
                .cmp(&a.priority)
                .then(a.updated_at.cmp(&b.updated_at))
        });
        let department_name = department.as_ref().map(|d| d.name.clone());
        let summary_of = |e: &Employee| {
            EmployeeSummary::of(
                e,
                if e.department_id == employee.department_id {
                    department_name.clone()
                } else {
                    None
                },
            )
        };
        Ok(EmployeeProfileView {
            company_name: company.name.clone(),
            chain_of_command: self.org.chain_of_command(id).await?,
            direct_reports: self
                .org
                .direct_reports(id)
                .await?
                .iter()
                .map(summary_of)
                .collect(),
            effective_tools,
            approval_policy: self.org.approval_policy_of(id).await?,
            company_approval_policy: company.policy.approval_policy,
            permissions,
            unbacked_tools,
            workload: self
                .tasks
                .employee_workload(employee.company_id)
                .await?
                .into_iter()
                .find(|w| w.employee == id),
            current_run: runs
                .iter()
                .find(|r| !r.status.is_terminal())
                .map(|r| look.summary(r)),
            open_tasks,
            recent_runs: runs.iter().map(|r| look.summary(r)).collect(),
            handovers: self.engine.store().handovers_for_employee(id, 20).await?,
            recent_tool_calls: self.tools.audit().for_employee(id, 30).await?,
            department,
            employee,
        })
    }

    pub async fn task_view(&self, id: TaskId) -> CoreResult<TaskView> {
        let detail = self.tasks.task_detail(id).await?;
        let company = self.org.get_company(detail.task.company).await?;
        let employee = match detail.task.assignee {
            Some(e) => self.org.get_employee(e).await.ok(),
            None => None,
        };
        let left_assignee = employee
            .as_ref()
            .filter(|_| !detail.task.status.is_terminal())
            .and_then(LeftAssignee::of);
        let assignee = employee.map(|e| EmployeeSummary::of(&e, None));
        let running = self.running_map();
        let titles = HashMap::from([(id, detail.task.title.clone())]);
        let runs = self.engine.store().list_for_task(id).await?;
        let mut tool_calls = Vec::new();
        for run in &runs {
            tool_calls.extend(self.tools.audit().for_run(run.id).await?);
        }
        tool_calls.sort_by_key(|a| a.at);
        let approvals = self
            .tools
            .approvals()
            .list(None, Some(detail.task.company), 1000)
            .await?
            .into_iter()
            .filter(|a| a.task_id == Some(id))
            .collect();
        Ok(TaskView {
            company_name: company.name,
            assignee,
            timeline: self.tasks.task_timeline(id, 200).await?,
            runs: runs
                .iter()
                .map(|r| summarize(r, &titles, &running))
                .collect(),
            tool_calls,
            approvals,
            executing: running.contains_key(&id),
            last_error: self.work_error(id),
            left_assignee,
            detail,
        })
    }

    pub async fn run_detail(&self, actor: &Actor, id: RunId) -> CoreResult<RunDetail> {
        let store = self.engine.store();
        let run = store.get(id).await?;
        let company = self
            .require_run(actor, Action::RunView, run.id, run.employee_id)
            .await?;
        let mut transcript = store.messages(id).await?;
        let mut executions = store.executions(id).await?;
        let mut sources = Sources::default();
        if let Some(c) = company {
            let work = Work::Run(id);
            sources = self
                .knowledge_sources(actor, c, std::slice::from_ref(&work))
                .await?
                .remove(&work)
                .unwrap_or_default();
        }
        if let Some(concealed) = self.concealed_for(actor, id, company).await? {
            concealed.conceal(&mut transcript);
            concealed.conceal_executions(&mut executions);
        }
        let mut titles = HashMap::new();
        if let Some(task) = run.task_id
            && let Ok(t) = self.tasks.get_task(task).await
        {
            titles.insert(task, t.title);
        }
        Ok(RunDetail {
            run: summarize(&run, &titles, &self.running_map()),
            objective: run.objective.clone(),
            notes: run.state.notes.clone(),
            result: run.state.result.clone(),
            cut_offs: run.state.cut_offs.clone(),
            transcript,
            executions,
            sources,
            handovers: store.handovers(id).await?,
            tool_calls: self.tools.audit().for_run(id).await?,
            project_notes: aai_workforce::ProjectNotesStore::new(self.db.pool().clone())
                .get(id)
                .await?,
            trace: crate::run_trace::RunTraceStore::new(self.db.clone())
                .trace(
                    id,
                    self.gateway.usage(),
                    &store.rewinds(id).await?,
                    &self.catalog,
                )
                .await?,
        })
    }
}
