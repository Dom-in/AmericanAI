//! What a command from Discord does. Each one runs as the owner with a
//! session made for it and ended after it (`AuthStrength::PairedChat`), so
//! the permission check limits it whatever the code here asks for.
//!
//! Refused outright: anything while the app is locked or the emergency stop
//! is on (the stop itself is engaged before this is reached).

use super::names::{Match, Named, exactly, leading};
use crate::AppCore;
use crate::change_audit::ChangeRecord;
use crate::phone_link::ChannelActors;
use crate::team_chat::CHAT_REPLY_KIND;
use aai_core::id::{CompanyId, EmployeeId};
use aai_core::{CoreError, CoreResult, Event, EventKind};
use aai_org::PauseScope;
use aai_ownerlink::LOCKED_REPLY;
use aai_ownerlink::discord::{ChatCaller, ChatCommand, ChatCommands, ChatReply, HELP};
use aai_security::{Action, Actor, Decision, Resource};
use aai_tasks::{NewTask, Task, TaskFilter, TaskStatus};
use async_trait::async_trait;
use serde_json::json;
use std::collections::HashMap;
use std::sync::Arc;

const STOPPED: &str = "The emergency stop is on. Release it in the app on your PC.";
const NOT_DONE: &str = "That did not work. Look in the app on your PC.";
const LISTED: usize = 10;
const MAX_TITLE: usize = 200;

pub(super) struct CoreCommands {
    core: AppCore,
    actors: Arc<dyn ChannelActors>,
}

type Company = Named<CompanyId>;
type Employee = Named<EmployeeId>;

fn text(s: impl Into<String>) -> CoreResult<ChatReply> {
    Ok(ChatReply::Text(s.into()))
}

#[async_trait]
impl ChatCommands for CoreCommands {
    async fn run(&self, caller: &ChatCaller, command: ChatCommand) -> ChatReply {
        if self.actors.is_locked() {
            return ChatReply::Text(LOCKED_REPLY.into());
        }
        if self.core.is_stopped() {
            return ChatReply::Text(STOPPED.into());
        }
        let actor = match self
            .actors
            .chat_actor("discord".into(), caller.sender_hash.clone())
            .await
        {
            Ok(a) => a,
            Err(e) => {
                tracing::warn!(error = %e, "no session for a Discord command");
                return ChatReply::Text(NOT_DONE.into());
            }
        };
        // Locked while the session was being made: give it back unused.
        let result = if self.actors.is_locked() {
            text(LOCKED_REPLY)
        } else {
            self.carry_out(&actor, caller, command).await
        };
        self.actors.end(actor).await;
        result.unwrap_or_else(|e| ChatReply::Text(told(e)))
    }
}

/// What the person may read of an error; the rest is in the log.
fn told(e: CoreError) -> String {
    match e {
        CoreError::Invalid(why) | CoreError::Conflict(why) | CoreError::PermissionDenied(why) => {
            format!("Not done: {why}")
        }
        CoreError::Refused(r) => format!("Not done: {}", r.message),
        other => {
            tracing::warn!(error = %other, "a Discord command failed");
            NOT_DONE.into()
        }
    }
}

impl CoreCommands {
    pub(super) fn new(core: AppCore, actors: Arc<dyn ChannelActors>) -> Self {
        Self { core, actors }
    }

    async fn carry_out(
        &self,
        actor: &Actor,
        caller: &ChatCaller,
        command: ChatCommand,
    ) -> CoreResult<ChatReply> {
        match command {
            ChatCommand::Help => text(HELP),
            ChatCommand::Status => self.status(actor).await,
            ChatCommand::Tasks => self.tasks(actor).await,
            ChatCommand::NewTask { who, title } => self.new_task(actor, who, &title).await,
            ChatCommand::Ask(rest) => self.ask(actor, &rest).await,
            ChatCommand::Say(body) => self.say(actor, caller, &body).await,
            ChatCommand::Pause(what) => self.pause(actor, what).await,
            // The link engages it before anything reaches this.
            ChatCommand::Stop => text(STOPPED),
            // The link decides these under the owner link's rules, through
            // `CoreDecisions`; a command session never does.
            ChatCommand::Decide { .. } => text("Decide approvals in the app."),
        }
    }

    /// The companies the person may do `action` in. None at all is a
    /// refusal, on record.
    async fn companies(&self, actor: &Actor, action: Action) -> CoreResult<Vec<Company>> {
        let mut allowed = Vec::new();
        let mut refused = None;
        for c in self.core.org.list_companies().await? {
            let resource = Resource::Company(c.id);
            match self
                .core
                .security
                .authorize(actor, action, &resource)
                .await?
            {
                Decision::Allow => allowed.push(Named {
                    id: c.id,
                    name: c.name,
                    company: None,
                }),
                _ => refused = Some(resource),
            }
        }
        if allowed.is_empty()
            && let Some(resource) = refused
        {
            self.core.security.require(actor, action, &resource).await?;
        }
        Ok(allowed)
    }

    async fn employees(&self, companies: &[Company]) -> CoreResult<Vec<Employee>> {
        let mut out = Vec::new();
        for c in companies {
            for e in self.core.org.list_employees(c.id, false).await? {
                out.push(Named {
                    id: e.id,
                    name: e.name,
                    company: Some(c.name.clone()),
                });
            }
        }
        Ok(out)
    }

    /// Open tasks, without the ones that only stand for a chat answer.
    async fn open_tasks(&self, company: CompanyId) -> CoreResult<Vec<Task>> {
        let mut filter = TaskFilter::company(company);
        for s in OPEN {
            filter = filter.with_status(*s);
        }
        let mut tasks = self.core.tasks.list_tasks(&filter).await?;
        tasks.retain(|t| t.spec.kind.as_deref() != Some(CHAT_REPLY_KIND));
        Ok(tasks)
    }

    async fn status(&self, actor: &Actor) -> CoreResult<ChatReply> {
        let companies = self.companies(actor, Action::TaskView).await?;
        if companies.is_empty() {
            return text("There is no company yet. Create one in the app.");
        }
        let people = self.employees(&companies).await?;
        let working: Vec<&str> = {
            let running = self.core.work_running();
            people
                .iter()
                .filter(|e| running.iter().any(|w| w.employee_id == Some(e.id)))
                .map(|e| e.name.as_str())
                .collect()
        };
        let (mut open, mut waiting) = (0, 0);
        for c in &companies {
            open += self.open_tasks(c.id).await?.len();
            waiting += self.core.approvals_pending(Some(c.id)).await?.len();
        }
        let mut lines = vec![match working.len() {
            0 => "Nobody is working right now.".to_string(),
            _ => format!("Working now: {}.", working.join(", ")),
        }];
        lines.push(match open {
            0 => "No open tasks.".into(),
            1 => "1 open task.".into(),
            n => format!("{n} open tasks."),
        });
        if waiting > 0 {
            let what = if waiting == 1 {
                "action waits"
            } else {
                "actions wait"
            };
            lines.push(format!(
                "{waiting} {what} for your approval. Decide in the app on your PC."
            ));
        }
        text(lines.join("\n"))
    }

    async fn tasks(&self, actor: &Actor) -> CoreResult<ChatReply> {
        let companies = self.companies(actor, Action::TaskView).await?;
        let names: HashMap<EmployeeId, String> = self
            .employees(&companies)
            .await?
            .into_iter()
            .map(|e| (e.id, e.name))
            .collect();
        let mut lines = Vec::new();
        let mut total = 0;
        for c in &companies {
            let tasks = self.open_tasks(c.id).await?;
            if tasks.is_empty() {
                continue;
            }
            total += tasks.len();
            if companies.len() > 1 {
                lines.push(format!("**{}**", c.name));
            }
            for t in tasks.iter().take(LISTED) {
                let who = t.assignee.and_then(|a| names.get(&a));
                let who = who.map(|n| format!(", {n}")).unwrap_or_default();
                lines.push(format!("- {} ({}{who})", t.title, state(t.status)));
            }
            if tasks.len() > LISTED {
                lines.push(format!("- and {} more", tasks.len() - LISTED));
            }
        }
        if total == 0 {
            return text("There are no open tasks.");
        }
        text(lines.join("\n"))
    }

    async fn new_task(
        &self,
        actor: &Actor,
        who: Option<String>,
        title: &str,
    ) -> CoreResult<ChatReply> {
        if title.is_empty() {
            return text("What should be done? Write **new task:** and a title.");
        }
        if title.chars().count() > MAX_TITLE {
            return text(format!(
                "A title has at most {MAX_TITLE} characters. Write the details to an employee, or in the app."
            ));
        }
        let companies = self.companies(actor, Action::TaskCreate).await?;
        let people = self.employees(&companies).await?;
        let (company, assignee) = match who {
            None => match companies.as_slice() {
                [] => return text("There is no company yet. Create one in the app."),
                [one] => (one.id, None),
                _ => {
                    return text(format!(
                        "In which company? Write **new task in {}:** and the title. You have {}.",
                        companies[0].name,
                        names(&companies)
                    ));
                }
            },
            Some(who) => match (exactly(&who, &people), exactly(&who, &companies)) {
                (Match::One(e), Match::None) => {
                    (self.core.org.get_employee(e).await?.company_id, Some(e))
                }
                (Match::None, Match::One(c)) => (c, None),
                (Match::None, Match::None) => return text(unknown(&who, &people)),
                _ => return text(several(&who)),
            },
        };
        self.core
            .security
            .require_and_record(
                actor,
                Action::TaskCreate,
                &Resource::Task {
                    company,
                    task: None,
                },
                json!({ "title": title, "assignee": assignee, "from": "discord" }),
            )
            .await?;
        let mut new = NewTask::new(company, title);
        new.assignee = assignee;
        if assignee.is_some() {
            new.status = Some(TaskStatus::Ready);
        }
        let task = self.core.owner_tasks().create_task(new).await?;
        let Some(employee) = assignee else {
            return text(format!("Added to the tasks: {}", task.title));
        };
        let name = self.core.org.get_employee(employee).await?.name;
        // The same start as the button in the app: grants, budgets, pauses
        // and approvals apply.
        match self.core.start_task_work(task.id).await {
            Ok(_) => text(format!("{name} starts on it: {}", task.title)),
            Err(e) => text(format!("Given to {name}, but not started. {}", told(e))),
        }
    }

    async fn ask(&self, actor: &Actor, rest: &str) -> CoreResult<ChatReply> {
        let companies = self.companies(actor, Action::EmployeeMessage).await?;
        let people = self.employees(&companies).await?;
        if rest.is_empty() {
            return text(format!(
                "Whom? Write **ask** with a name and your question. You have {}.",
                names(&people)
            ));
        }
        match leading(rest, &people) {
            (Match::One(e), "") => {
                let name = self.core.org.get_employee(e).await?.name;
                text(format!("What do you want to say to {name}?"))
            }
            (Match::One(e), body) => self.post(actor, e, body).await,
            (Match::Several, _) => text(several(rest.split(' ').next().unwrap_or(rest))),
            (Match::None, _) => text(unknown(
                rest.split([' ', ':', ',']).next().unwrap_or(rest),
                &people,
            )),
        }
    }

    async fn say(&self, actor: &Actor, caller: &ChatCaller, body: &str) -> CoreResult<ChatReply> {
        match caller.talking_to.as_deref().map(str::parse::<EmployeeId>) {
            Some(Ok(e)) => self.post(actor, e, body).await,
            _ => text("Who is that for? Write **ask** with a name first, or **help**."),
        }
    }

    async fn post(&self, actor: &Actor, to: EmployeeId, body: &str) -> CoreResult<ChatReply> {
        let message = self.core.team_chat_post(actor, to, body).await?;
        let name = self.core.org.get_employee(to).await?.name;
        Ok(ChatReply::Asked {
            text: format!("Sent to {name}."),
            message_id: message.id.to_string(),
            employee_id: to.to_string(),
        })
    }

    async fn pause(&self, actor: &Actor, what: Option<String>) -> CoreResult<ChatReply> {
        let companies = self.companies(actor, Action::WorkPause).await?;
        let people = self.employees(&companies).await?;
        let (scope, company, name) = match what {
            None => match companies.as_slice() {
                [one] => (PauseScope::Company(one.id), one.id, one.name.clone()),
                _ => {
                    return text(format!(
                        "Pause what? Write **pause** with the name of a company or an employee. You have {}.",
                        names(&companies)
                    ));
                }
            },
            Some(what) => match (exactly(&what, &people), exactly(&what, &companies)) {
                (Match::One(e), Match::None) => {
                    let e = self.core.org.get_employee(e).await?;
                    (PauseScope::Employee(e.id), e.company_id, e.name)
                }
                (Match::None, Match::One(c)) => {
                    let c = self.core.org.get_company(c).await?;
                    (PauseScope::Company(c.id), c.id, c.name)
                }
                (Match::None, Match::None) => return text(unknown(&what, &people)),
                _ => return text(several(&what)),
            },
        };
        self.core
            .security
            .require(actor, Action::WorkPause, &Resource::Company(company))
            .await?;
        let reason = "paused from Discord";
        let record = self.core.pause_work(scope, reason, actor).await?;
        self.core
            .record_change(
                actor,
                ChangeRecord::new("org.pause", "pause")
                    .id(&record.id)
                    .company(company)
                    .details(json!({ "scope": scope, "reason": reason })),
            )
            .await;
        self.core.bus.publish(Event::new(
            EventKind::WorkPaused,
            "Work was paused",
            json!({
                "company_id": company,
                "employee_id": match scope { PauseScope::Employee(e) => Some(e), _ => None },
                "scope": scope,
                "pause": record.id,
            }),
        ));
        text(format!(
            "{name} is paused: no new work starts. Resume in the app on your PC."
        ))
    }
}

const OPEN: &[TaskStatus] = &[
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
];

fn state(s: TaskStatus) -> &'static str {
    match s {
        TaskStatus::Backlog | TaskStatus::Planned | TaskStatus::Ready => "not started",
        TaskStatus::Assigned => "given out",
        TaskStatus::InProgress => "in progress",
        TaskStatus::Waiting => "waiting",
        TaskStatus::Blocked => "blocked",
        TaskStatus::Reviewing => "in review",
        TaskStatus::Testing => "being tested",
        TaskStatus::Failed => "failed",
        TaskStatus::Paused => "paused",
        TaskStatus::Completed => "done",
        TaskStatus::Cancelled => "cancelled",
    }
}

fn names<T>(list: &[Named<T>]) -> String {
    const SHOWN: usize = 15;
    if list.is_empty() {
        return "nobody yet".into();
    }
    let shown: Vec<&str> = list.iter().take(SHOWN).map(|n| n.name.as_str()).collect();
    let more = match list.len().saturating_sub(SHOWN) {
        0 => String::new(),
        n => format!(" and {n} more"),
    };
    format!("{}{more}", shown.join(", "))
}

fn unknown(who: &str, people: &[Employee]) -> String {
    format!(
        "I do not know \"{}\". Your employees: {}.",
        who.trim(),
        names(people)
    )
}

fn several(who: &str) -> String {
    format!(
        "There is more than one \"{0}\". Write the company too: **{0} in** and its name.",
        who.trim()
    )
}
