//! Answers about the state of things, built from the records only. The
//! model chooses *which* question is being asked; the answer itself is
//! composed here from the task engine, the organisation, the planner and
//! the assistant's own delegations, never written by a model.

use crate::Assistant;
use crate::action::{StateQuery, clip};
use crate::model::*;
use crate::service::{describe, task_link};
use aai_core::CoreResult;
use aai_core::id::{CompanyId, EmployeeId};
use aai_org::{Company, Employee};
use aai_planner::SessionStatus;
use aai_tasks::{ReasonSource, Task, TaskFilter, TaskStatus};
use chrono::{DateTime, Local, TimeZone, Utc};
use std::collections::HashMap;

/// Most items listed in one answer.
const LIST_LIMIT: usize = 12;

struct CompanyState {
    company: Company,
    employees: HashMap<EmployeeId, Employee>,
    tasks: Vec<Task>,
}

impl CompanyState {
    fn assignee(&self, task: &Task) -> Option<&Employee> {
        task.assignee.and_then(|e| self.employees.get(&e))
    }
}

/// Start of the owner's local day, in UTC.
fn local_day_start(now: DateTime<Utc>) -> DateTime<Utc> {
    let local = now.with_timezone(&Local);
    local
        .date_naive()
        .and_hms_opt(0, 0, 0)
        .and_then(|midnight| Local.from_local_datetime(&midnight).earliest())
        .map(|t| t.with_timezone(&Utc))
        .unwrap_or(now - chrono::Duration::hours(24))
}

fn quoted(title: &str) -> String {
    format!("\u{201c}{}\u{201d}", clip(title, 100))
}

fn needs_owner(task: &Task) -> Option<String> {
    let reason = task
        .status_reason
        .as_ref()
        .map(|r| r.message.trim())
        .filter(|m| !m.is_empty());
    match task.status {
        TaskStatus::Waiting => Some(format!(
            "waiting: {}",
            clip(reason.unwrap_or("no reason given"), 200)
        )),
        TaskStatus::Blocked
            if task
                .status_reason
                .as_ref()
                .is_none_or(|r| r.source == ReasonSource::Manual) =>
        {
            Some(format!(
                "blocked: {}",
                clip(reason.unwrap_or("no reason given"), 200)
            ))
        }
        TaskStatus::Failed => {
            let why = task
                .result
                .as_ref()
                .and_then(|r| r.failure.as_ref())
                .map(|f| f.message.trim().to_string())
                .filter(|m| !m.is_empty())
                .or(reason.map(str::to_string))
                .unwrap_or_else(|| "no reason recorded".into());
            Some(format!("failed: {}", clip(&why, 200)))
        }
        _ => None,
    }
}

fn bullet_list(items: &[TodayItem], header: &str) -> String {
    let mut out = header.to_string();
    for i in items.iter().take(LIST_LIMIT) {
        out.push_str(&format!(
            "\n- {}: {} ({})",
            i.company_name,
            quoted(&i.title),
            i.detail
        ));
    }
    if items.len() > LIST_LIMIT {
        out.push_str(&format!("\n\u{2026}and {} more.", items.len() - LIST_LIMIT));
    }
    out
}

fn links_of(items: &[TodayItem]) -> Vec<Link> {
    items
        .iter()
        .take(LIST_LIMIT)
        .map(|i| Link::new(i.kind, &i.id, clip(&i.title, 120)))
        .collect()
}

impl Assistant {
    async fn company_states(&self, statuses: &[TaskStatus]) -> CoreResult<Vec<CompanyState>> {
        let mut out = Vec::new();
        let mut companies = self.inner.org.list_companies().await?;
        companies.sort_by_key(|c| c.name.to_lowercase());
        for company in companies {
            let employees = self
                .inner
                .org
                .list_employees(company.id, true)
                .await?
                .into_iter()
                .map(|e| (e.id, e))
                .collect();
            let tasks = self
                .inner
                .tasks
                .list_tasks(&TaskFilter {
                    company: Some(company.id),
                    statuses: statuses.to_vec(),
                    ..TaskFilter::default()
                })
                .await?;
            out.push(CompanyState {
                company,
                employees,
                tasks,
            });
        }
        Ok(out)
    }

    /// The "Today" panel: what needs the owner, what is running, what was
    /// finished since the start of the owner's local day.
    pub async fn today(&self) -> CoreResult<Today> {
        self.today_since(local_day_start(self.now())).await
    }

    /// [`Assistant::today`] with an explicit start of the day.
    pub async fn today_since(&self, day_start: DateTime<Utc>) -> CoreResult<Today> {
        let states = self
            .company_states(&[
                TaskStatus::InProgress,
                TaskStatus::Reviewing,
                TaskStatus::Testing,
                TaskStatus::Waiting,
                TaskStatus::Blocked,
                TaskStatus::Failed,
                TaskStatus::Completed,
            ])
            .await?;
        let mut today = Today::default();
        for s in &states {
            let name = s.company.name.clone();
            let item = |task: &Task, detail: String| TodayItem {
                kind: LinkKind::Task,
                id: task.id.to_string(),
                company_id: Some(s.company.id),
                company_name: name.clone(),
                title: task.title.clone(),
                detail,
                status: task.status.as_str().to_string(),
            };
            for task in &s.tasks {
                if let Some(detail) = needs_owner(task) {
                    today.needs_you.push(item(task, detail));
                } else if task.status.is_work() {
                    let who = s
                        .assignee(task)
                        .map(|e| format!("{} is on it", e.name))
                        .unwrap_or_else(|| "nobody assigned".into());
                    let detail = match &task.phase {
                        Some(p) => format!("{who}, {p}"),
                        None => format!("{who}, {}", task.status.as_str().replace('_', " ")),
                    };
                    today.in_progress.push(item(task, detail));
                } else if task.status == TaskStatus::Completed
                    && task.completed_at.is_some_and(|t| t >= day_start)
                {
                    let who = s
                        .assignee(task)
                        .map(|e| format!("done by {}", e.name))
                        .unwrap_or_else(|| "done".into());
                    today.done_today.push(item(task, who));
                }
            }
            if let Some(desk) = &self.inner.planning {
                for plan in desk.sessions(s.company.id).await? {
                    let detail = match plan.status {
                        SessionStatus::AwaitingApproval => "plan waiting for your OK".to_string(),
                        SessionStatus::NeedsAnswers => format!(
                            "{} question{} for you",
                            plan.open_questions,
                            if plan.open_questions == 1 { "" } else { "s" }
                        ),
                        _ => continue,
                    };
                    today.needs_you.push(TodayItem {
                        kind: LinkKind::PlanSession,
                        id: plan.id.to_string(),
                        company_id: Some(s.company.id),
                        company_name: name.clone(),
                        title: plan.objective.clone(),
                        detail,
                        status: plan.status.as_str().to_string(),
                    });
                }
            }
        }
        for p in self.inner.store.open_proposals().await? {
            let company: Option<CompanyId> = match p.actions.as_slice() {
                [only] => Some(only.company),
                _ => None,
            };
            let company_name = match p.actions.as_slice() {
                [only] => only.company_name.clone(),
                many => format!("{} companies", many.len()),
            };
            today.needs_you.push(TodayItem {
                kind: LinkKind::Proposal,
                id: p.id.to_string(),
                company_id: company,
                company_name,
                title: p
                    .actions
                    .iter()
                    .map(describe)
                    .collect::<Vec<_>>()
                    .join("; "),
                detail: "waiting for your OK to send".into(),
                status: p.status.as_str().to_string(),
            });
        }
        Ok(today)
    }

    /// Answer a state question from the records. Returns the text and links
    /// to what it mentions.
    pub async fn answer(&self, query: StateQuery) -> CoreResult<(String, Vec<Link>)> {
        match query {
            StateQuery::WorkInProgress => {
                let t = self.today().await?;
                if t.in_progress.is_empty() {
                    return Ok(("Nobody is working on anything right now.".into(), vec![]));
                }
                Ok((
                    bullet_list(&t.in_progress, "Right now:"),
                    links_of(&t.in_progress),
                ))
            }
            StateQuery::NeedsOwner => {
                let t = self.today().await?;
                if t.needs_you.is_empty() {
                    return Ok(("Nothing is waiting for you.".into(), vec![]));
                }
                Ok((
                    bullet_list(&t.needs_you, "Waiting for you:"),
                    links_of(&t.needs_you),
                ))
            }
            StateQuery::DoneToday => {
                let t = self.today().await?;
                if t.done_today.is_empty() {
                    return Ok(("Nothing has been finished today yet.".into(), vec![]));
                }
                Ok((
                    bullet_list(
                        &t.done_today,
                        &format!("Finished today ({}):", t.done_today.len()),
                    ),
                    links_of(&t.done_today),
                ))
            }
            StateQuery::Delegations => self.answer_delegations().await,
            StateQuery::Companies => self.answer_companies().await,
        }
    }

    /// Delegations as the UI lists them (oldest first): each with its
    /// company's name and where the work stands now, from the records.
    pub async fn delegation_views(&self, open_only: bool) -> CoreResult<Vec<DelegationView>> {
        let names: HashMap<CompanyId, String> = self
            .inner
            .org
            .list_companies()
            .await?
            .into_iter()
            .map(|c| (c.id, c.name))
            .collect();
        let mut out = Vec::new();
        for d in self.inner.store.delegations(open_only).await? {
            let company_name = names
                .get(&d.company_id)
                .cloned()
                .unwrap_or_else(|| "a company".into());
            let (status, status_detail) = self.where_it_stands(&d).await?;
            out.push(DelegationView {
                delegation: d,
                company_name,
                status,
                status_detail,
            });
        }
        Ok(out)
    }

    async fn where_it_stands(&self, d: &Delegation) -> CoreResult<(Option<String>, String)> {
        if let Some(t) = d.task_id {
            let task = match self.inner.tasks.get_task(t).await {
                Ok(task) => task,
                Err(aai_tasks::TaskError::NotFound { .. }) => {
                    return Ok((None, "no longer on the board".into()));
                }
                Err(e) => return Err(e.into()),
            };
            let who = match task.assignee {
                Some(e) => self.inner.org.get_employee(e).await.ok().map(|e| e.name),
                None => None,
            };
            let detail = match task.status {
                TaskStatus::Backlog | TaskStatus::Planned | TaskStatus::Ready => {
                    "waiting for someone to pick it up".to_string()
                }
                TaskStatus::Assigned => match &who {
                    Some(n) => format!("{n} has it, not started yet"),
                    None => "assigned, not started yet".into(),
                },
                TaskStatus::InProgress | TaskStatus::Reviewing | TaskStatus::Testing => {
                    let doing = match task.status {
                        TaskStatus::Reviewing => "reviewing it",
                        TaskStatus::Testing => "testing it",
                        _ => "working on it",
                    };
                    match &who {
                        Some(n) => format!("{n} is {doing}"),
                        None => doing.to_string(),
                    }
                }
                TaskStatus::Completed if d.kind == DelegationKind::Question => "answered".into(),
                TaskStatus::Completed => "done".into(),
                TaskStatus::Cancelled => "cancelled".into(),
                TaskStatus::Paused => "on hold".into(),
                _ => needs_owner(&task).unwrap_or_else(|| task.status.as_str().replace('_', " ")),
            };
            return Ok((Some(task.status.as_str().to_string()), detail));
        }
        if d.kind != DelegationKind::Planning {
            return Ok((None, "no longer on the board".into()));
        }
        let (Some(id), Some(desk)) = (d.plan_session_id, &self.inner.planning) else {
            return Ok(match d.outcome {
                Some(_) => (None, "planning did not start".into()),
                None => (None, "planning is starting".into()),
            });
        };
        let Some(s) = desk.session(id).await? else {
            return Ok((None, "planning session removed".into()));
        };
        let detail = match s.status {
            SessionStatus::Drafting => "the CEO is drafting a plan".to_string(),
            SessionStatus::NeedsAnswers => format!(
                "{} question{} for you",
                s.open_questions,
                if s.open_questions == 1 { "" } else { "s" }
            ),
            SessionStatus::AwaitingApproval => "plan ready for your approval".into(),
            SessionStatus::Approved => "approved, being set up".into(),
            SessionStatus::Applied => "approved and set up".into(),
            SessionStatus::Rejected => "rejected".into(),
            SessionStatus::Failed => format!(
                "planning failed: {}",
                clip(
                    s.failure_reason.as_deref().unwrap_or("no reason recorded"),
                    200
                )
            ),
        };
        Ok((Some(s.status.as_str().to_string()), detail))
    }

    async fn answer_delegations(&self) -> CoreResult<(String, Vec<Link>)> {
        let open = self.delegation_views(true).await?;
        if open.is_empty() {
            return Ok(("You have no requests in flight.".into(), vec![]));
        }
        let mut lines = Vec::new();
        let mut links = Vec::new();
        for v in open.iter().take(LIST_LIMIT) {
            let d = &v.delegation;
            if let Some(t) = d.task_id {
                links.push(task_link(t, &d.title));
            } else if let Some(p) = d.plan_session_id {
                links.push(Link::new(
                    LinkKind::PlanSession,
                    p,
                    format!("Plan: {}", clip(&d.title, 100)),
                ));
            }
            let what = match d.kind {
                DelegationKind::Task => "task",
                DelegationKind::Question => "question",
                DelegationKind::Planning => "plan",
            };
            lines.push(format!(
                "- {}: {what} {}: {}",
                v.company_name,
                quoted(&d.title),
                v.status_detail
            ));
        }
        let mut text = format!(
            "I'm following {} request{}:\n{}",
            open.len(),
            if open.len() == 1 { "" } else { "s" },
            lines.join("\n")
        );
        if open.len() > LIST_LIMIT {
            text.push_str(&format!("\n\u{2026}and {} more.", open.len() - LIST_LIMIT));
        }
        Ok((text, links))
    }

    async fn answer_companies(&self) -> CoreResult<(String, Vec<Link>)> {
        let states = self
            .company_states(&[
                TaskStatus::Backlog,
                TaskStatus::Planned,
                TaskStatus::Ready,
                TaskStatus::Assigned,
                TaskStatus::InProgress,
                TaskStatus::Waiting,
                TaskStatus::Blocked,
                TaskStatus::Reviewing,
                TaskStatus::Testing,
                TaskStatus::Failed,
                TaskStatus::Paused,
            ])
            .await?;
        if states.is_empty() {
            return Ok((
                "You don't have a company yet. Create one and I can send it work.".into(),
                vec![],
            ));
        }
        let mut lines = Vec::new();
        let mut links = Vec::new();
        for s in &states {
            let people = s.employees.values().filter(|e| e.is_employed()).count();
            let open = s.tasks.len();
            let working = s.tasks.iter().filter(|t| t.status.is_work()).count();
            lines.push(format!(
                "- {}: {people} {}, {open} open task{}, {working} in progress",
                s.company.name,
                if people == 1 { "person" } else { "people" },
                if open == 1 { "" } else { "s" },
            ));
            links.push(Link::new(
                LinkKind::Company,
                s.company.id,
                s.company.name.clone(),
            ));
        }
        Ok((
            format!(
                "You have {} compan{}:\n{}",
                states.len(),
                if states.len() == 1 { "y" } else { "ies" },
                lines.join("\n")
            ),
            links,
        ))
    }
}
