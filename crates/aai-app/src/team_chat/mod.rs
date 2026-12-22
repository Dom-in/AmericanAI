//! The owner's conversations with employees, over the one message store the
//! employees' `message.*` tools already post to (aai-comms). Nothing is
//! stored twice: this module lists, pages, posts and marks read;
//! [`replies`] gets the owner's messages answered, [`store`] keeps what
//! became of each and [`view`] shows it.
//!
//! Every call is authorised as `employee.message` (a signed-in person, role
//! and company scope); refusals are audited by the security service and
//! every message is audited with its text before it is stored.
//!
//! Everyone has conversations of their own. Only an owner writes as the
//! owner; an admin or a manager writes as themselves, with their own unread
//! counts, and sees nothing of the owner's conversations here.
//!
//! What an employee writes is untrusted text to show. What the owner writes
//! is a message: it never approves a held call and never changes a grant,
//! a budget or a pause. Those have their own commands and checks.

mod archive;
mod channels;
mod cli;
mod context;
mod lessons;
mod news;
mod queue;
mod record;
mod replies;
mod store;
mod tools;
mod view;

pub use channels::ChannelDraft;
pub use cli::ChatDelta;
pub(crate) use context::{ChatPreparer, asked_in_chat};
pub use lessons::ChatLessons;
pub(crate) use news::NewsPreparer;
pub use queue::QueuedMessage;
pub use record::{
    RecordCompany, RecordConversation, RecordHits, RecordKind, RecordList, RecordPerson,
    RecordQuery, RecordThread,
};
pub use replies::CHAT_REPLY_KIND;
pub(crate) use replies::ChatState;
pub use store::{ChatNeed, HoldCause, ReplyPath, ReplyState, ReplyUsage};
pub use tools::{ChatQuote, QUOTE_MAX_CHARS};
pub use view::{
    ChatRunView, DelegatedView, DeliveryView, HeldAction, MessageDelivery, PlanView, ReplyView,
    ToolCount,
};

use crate::AppCore;
use aai_comms::{
    CommsError, CommsEvent, DirectSummary, LastMessage, Message, NewMessage, NewNotification,
    NotificationKind, Page, Participant, Severity,
};
use aai_core::id::{ChannelId, CompanyId, DepartmentId, EmployeeId, MessageId, RunId, TaskId};
use aai_core::{CoreError, CoreResult, Event, EventKind, Refusal, RefusalCode};
use aai_org::{Company, Employee, OrgService};
use aai_runtime::{AgentStatus, Run};
use aai_security::{Action, Actor, AuditEntry, AuditOutcome, Decision, Resource, Role};
use aai_storage::sqlx;
use serde::Serialize;
use serde_json::json;
use std::collections::{HashMap, HashSet};
use tokio::sync::broadcast::error::RecvError;

/// Longest message to an employee: one owner note holds it.
pub const MAX_CHAT_CHARS: usize = 15_000;

/// What an employee is doing, from the state of their unfinished runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ChatPresence {
    Idle,
    /// A run is unfinished but waits for something other than a person: a
    /// model, the end of a pause, or a restart of interrupted work.
    OnHold,
    /// A worker is driving a run right now.
    Working,
    /// A run waits for a person: a held action to decide, or a blocker.
    WaitingForYou,
}

/// [`ChatPresence`] with where it comes from.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ChatActivity {
    pub presence: ChatPresence,
    /// The run's recorded reason for waiting, when it has one.
    pub reason: Option<String>,
    pub run_id: Option<RunId>,
    pub task_id: Option<TaskId>,
}

impl ChatActivity {
    const IDLE: Self = Self {
        presence: ChatPresence::Idle,
        reason: None,
        run_id: None,
        task_id: None,
    };
}

/// One employee in the conversation list.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ChatRow {
    pub employee_id: EmployeeId,
    pub name: String,
    /// Their role in the company.
    pub title: String,
    pub department_id: Option<DepartmentId>,
    /// They left the company: the conversation can be read, not continued.
    pub retired: bool,
    /// `None` until the first message.
    pub channel_id: Option<ChannelId>,
    pub last_message: Option<LastMessage>,
    pub unread: u64,
    pub activity: ChatActivity,
    /// This person archived the conversation and nothing newer came since:
    /// it is kept out of their list until they look for it.
    pub archived: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ChatDepartment {
    pub id: DepartmentId,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ChatCompany {
    pub id: CompanyId,
    pub name: String,
    pub departments: Vec<ChatDepartment>,
    /// Hiring order. Retired employees appear only when there are messages.
    pub employees: Vec<ChatRow>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ChatList {
    /// The companies this person may message.
    pub companies: Vec<ChatCompany>,
    /// Sum of the unread counts of the rows that are not archived.
    pub unread: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ChatPage {
    pub employee_id: EmployeeId,
    /// `None` until the first message.
    pub channel_id: Option<ChannelId>,
    /// Oldest first.
    pub messages: Vec<Message>,
    pub has_more: bool,
    /// Where the owner had read up to; `None` when never marked.
    pub last_read_message_id: Option<MessageId>,
    pub unread: u64,
    /// What became of the person's own messages on this page.
    pub deliveries: Vec<DeliveryView>,
    /// The replies they led to, oldest first, and any in progress.
    pub replies: Vec<ReplyView>,
    /// Their messages the employee has not read, in the order they go out,
    /// also those outside this page.
    pub queue: Vec<QueuedMessage>,
}

/// Whether this employee's runs are offered our tools: the same condition as
/// `aai_workforce`'s `OrgStaff::profile`.
pub(crate) async fn runs_with_tools(org: &OrgService, e: &Employee) -> CoreResult<bool> {
    Ok(e.profile.model_policy.requires_tools && !org.effective_tools(e.id).await?.is_empty())
}

/// Who `actor` is in a conversation: the owner only with the owner's role.
pub(crate) fn speaker(actor: &Actor) -> CoreResult<Participant> {
    let person = actor.human().ok_or_else(|| {
        CoreError::PermissionDenied("only a signed-in person can use the chat".into())
    })?;
    Ok(match person.role() {
        Role::Owner => Participant::Owner,
        _ => Participant::Person(person.user_id().as_uuid()),
    })
}

impl AppCore {
    /// How an employee is told who writes, for anyone but the owner:
    /// "Mia (manager)".
    pub(crate) async fn person_label(&self, actor: &Actor) -> CoreResult<Option<String>> {
        match actor.human() {
            Some(p) if p.role() != Role::Owner => {
                let name = self.security.own_name(p).await?;
                Ok(Some(format!("{name} ({})", p.role().as_str())))
            }
            _ => Ok(None),
        }
    }

    async fn chat_employee(&self, actor: &Actor, id: EmployeeId) -> CoreResult<Employee> {
        let employee = self.org.get_employee(id).await?;
        self.security
            .require(
                actor,
                Action::EmployeeMessage,
                &chat_resource(employee.company_id, Some(id)),
            )
            .await?;
        Ok(employee)
    }

    /// The companies whose employees `actor` may write to. Refused, on
    /// record, when there are companies and none of them is theirs.
    async fn chat_companies(&self, actor: &Actor) -> CoreResult<Vec<Company>> {
        let mut allowed = Vec::new();
        let mut refused = None;
        for company in self.org.list_companies().await? {
            let resource = chat_resource(company.id, None);
            match self
                .security
                .authorize(actor, Action::EmployeeMessage, &resource)
                .await?
            {
                Decision::Allow => allowed.push(company),
                _ => refused = Some(resource),
            }
        }
        if allowed.is_empty()
            && let Some(resource) = refused
        {
            // Nothing at all is theirs to read: refuse, on record.
            self.security
                .require(actor, Action::EmployeeMessage, &resource)
                .await?;
        }
        Ok(allowed)
    }

    /// Every conversation `actor` may have, by company. The number of
    /// queries depends on the number of companies, not of employees.
    pub async fn team_chat_list(&self, actor: &Actor) -> CoreResult<ChatList> {
        let allowed = self.chat_companies(actor).await?;
        let mut directs: HashMap<EmployeeId, DirectSummary> = self
            .comms
            .direct_summaries(speaker(actor)?)
            .await?
            .into_iter()
            .filter_map(|d| Some((d.other.employee_id()?, d)))
            .collect();
        let mut activity = self.chat_activity().await?;
        let mut archived_at = self.chat_archived_at(actor).await?;
        let mut companies = Vec::new();
        let mut unread = 0;
        for company in allowed {
            let departments = self
                .org
                .list_departments(company.id)
                .await?
                .into_iter()
                .map(|d| ChatDepartment {
                    id: d.id,
                    name: d.name,
                })
                .collect();
            let mut employees = Vec::new();
            for e in self.org.list_employees(company.id, true).await? {
                let direct = directs.remove(&e.id);
                let retired = !e.is_employed();
                if retired && direct.as_ref().is_none_or(|d| d.last.is_none()) {
                    continue;
                }
                let activity = activity.remove(&e.id).unwrap_or(ChatActivity::IDLE);
                let last = direct.as_ref().and_then(|d| d.last.as_ref());
                let archived =
                    archive::stays_archived(archived_at.remove(&e.id), last, activity.presence);
                let row = ChatRow {
                    activity,
                    archived,
                    employee_id: e.id,
                    name: e.name,
                    title: e.title,
                    department_id: e.department_id,
                    retired,
                    channel_id: direct.as_ref().map(|d| d.channel_id),
                    unread: direct.as_ref().map_or(0, |d| d.unread),
                    last_message: direct.and_then(|d| d.last),
                };
                if !row.archived {
                    unread += row.unread;
                }
                employees.push(row);
            }
            companies.push(ChatCompany {
                id: company.id,
                name: company.name,
                departments,
                employees,
            });
        }
        Ok(ChatList { companies, unread })
    }

    /// What every employee with unfinished work is doing. What waits for a
    /// person outranks work under way, which outranks work on hold.
    async fn chat_activity(&self) -> CoreResult<HashMap<EmployeeId, ChatActivity>> {
        let running: HashMap<TaskId, _> = self
            .work_running()
            .into_iter()
            .map(|w| (w.task_id, w))
            .collect();
        let mut out: HashMap<EmployeeId, ChatActivity> = HashMap::new();
        let mut note = |employee, a: ChatActivity| {
            let seen = out.entry(employee).or_insert(ChatActivity::IDLE);
            if a.presence > seen.presence {
                *seen = a;
            }
        };
        let open: Vec<AgentStatus> = UNFINISHED.to_vec();
        let runs = self.engine.store().list_by_statuses(&open).await?;
        // A cancelled task can leave its run unfinished: nobody waits on it.
        let closed: HashSet<String> = sqlx::query_as::<_, (String,)>(
            "SELECT DISTINCT t.id FROM agent_runs r JOIN tasks t ON t.id = r.task_id
             WHERE r.status NOT IN ('completed', 'failed') AND t.status IN ('completed', 'cancelled')",
        )
        .fetch_all(self.db.pool())
        .await
        .map_err(aai_storage::StorageError::from)?
        .into_iter()
        .map(|(id,)| id)
        .collect();
        let mut with_run = HashSet::new();
        for run in &runs {
            if run.task_id.is_some_and(|t| closed.contains(&t.to_string())) {
                continue;
            }
            let executing = run.task_id.is_some_and(|t| running.contains_key(&t))
                || self.engine.is_executing(run.id);
            with_run.extend(run.task_id);
            note(run.employee_id, run_activity(run, executing));
        }
        // Answers of external agent programs have no run.
        for employee in self.chat.cli.employees() {
            note(
                employee,
                ChatActivity {
                    presence: ChatPresence::Working,
                    ..ChatActivity::IDLE
                },
            );
        }
        // A worker that has just been registered may not have made its run yet.
        for work in running.values() {
            if let Some(employee) = work.employee_id
                && !with_run.contains(&work.task_id)
            {
                note(
                    employee,
                    ChatActivity {
                        presence: ChatPresence::Working,
                        reason: None,
                        run_id: None,
                        task_id: Some(work.task_id),
                    },
                );
            }
        }
        Ok(out)
    }

    /// The conversation with an employee, if anything was written yet.
    pub(crate) async fn team_chat_channel(
        &self,
        actor: &Actor,
        employee: EmployeeId,
    ) -> CoreResult<Option<ChannelId>> {
        self.chat_employee(actor, employee).await?;
        let me = speaker(actor)?;
        let channel = self.comms.find_direct_channel(me, employee.into()).await?;
        Ok(channel.map(|c| c.id))
    }

    /// One page of the conversation with an employee. Reading marks nothing
    /// as read and creates nothing.
    pub async fn team_chat_page(
        &self,
        actor: &Actor,
        employee: EmployeeId,
        page: Page,
    ) -> CoreResult<ChatPage> {
        let company = self.chat_employee(actor, employee).await?.company_id;
        let me = speaker(actor)?;
        let mut out = ChatPage {
            employee_id: employee,
            channel_id: None,
            messages: Vec::new(),
            has_more: false,
            last_read_message_id: None,
            unread: 0,
            deliveries: Vec::new(),
            replies: Vec::new(),
            queue: Vec::new(),
        };
        let Some(channel) = self.comms.find_direct_channel(me, employee.into()).await? else {
            return Ok(out);
        };
        self.chat_cursor_in(me, channel.id, page.before.or(page.after))
            .await?;
        let got = self.comms.list_messages(channel.id, me, page).await?;
        out.channel_id = Some(channel.id);
        out.messages = got.messages;
        out.has_more = got.has_more;
        out.last_read_message_id = self
            .comms
            .read_state(channel.id, me)
            .await?
            .map(|s| s.last_read_message_id);
        out.unread = self.comms.unread_count(channel.id, me).await?;
        let ids: Vec<MessageId> = out.messages.iter().map(|m| m.id).collect();
        (out.deliveries, out.replies) = self.chat_outcomes(employee, me, &ids).await?;
        self.chat_sources(actor, company, &mut out.replies).await?;
        out.queue = self.chat_queue(employee, me).await?;
        Ok(out)
    }

    /// A cursor from another conversation would page from an arbitrary
    /// place. One whose message was deleted still works.
    async fn chat_cursor_in(
        &self,
        me: Participant,
        channel: ChannelId,
        cursor: Option<MessageId>,
    ) -> CoreResult<()> {
        let Some(id) = cursor else {
            return Ok(());
        };
        match self.comms.get_message(id, me).await {
            Ok(m) if m.channel_id != channel => Err(CoreError::Invalid(
                "that message belongs to another conversation".into(),
            )),
            Ok(_) | Err(CommsError::NotFound { .. }) => Ok(()),
            Err(e) => Err(e.into()),
        }
    }

    /// Write to an employee as the signed-in person. Audited as
    /// `employee.message`, before it is stored: without a record nothing is
    /// sent. The message is then taken up in the background (see [`replies`]).
    pub async fn team_chat_post(
        &self,
        actor: &Actor,
        employee: EmployeeId,
        body: &str,
    ) -> CoreResult<Message> {
        let to = self.chat_employee(actor, employee).await?;
        self.post_message(actor, &to, body, None).await
    }

    /// The one way a message of a signed-in person is put on record and
    /// stored, in that order. `to` comes from [`Self::chat_employee`].
    async fn post_message(
        &self,
        actor: &Actor,
        to: &Employee,
        body: &str,
        quoted: Option<MessageId>,
    ) -> CoreResult<Message> {
        if !to.is_employed() {
            return Err(Refusal::new(
                RefusalCode::EmployeeLeft,
                format!(
                    "{} no longer works here; the conversation can only be read",
                    to.name
                ),
            )
            .fact("employee", to.name.clone())
            .about("employee", to.id)
            .into());
        }
        if body.trim().is_empty() {
            return Err(CoreError::Invalid("the message is empty".into()));
        }
        if body.chars().count() > MAX_CHAT_CHARS {
            return Err(CoreError::Invalid(format!(
                "the message is longer than {MAX_CHAT_CHARS} characters"
            )));
        }
        let me = speaker(actor)?;
        let channel = self.comms.direct_channel(me, to.id.into()).await?;
        let mut new = NewMessage::chat(channel.id, me, body);
        if let Some(id) = quoted {
            new = new.reference_message(id);
        }
        let resource = chat_resource(to.company_id, Some(to.id));
        self.security
            .require(actor, Action::EmployeeMessage, &resource)
            .await?;
        let message = self.comms.post(new).await?;
        let mut details = json!({ "change": "send", "channel_id": channel.id, "message_id": message.id, "from": me.key(), "text": text_facts(body) });
        if let Some(id) = quoted {
            details["quoted_message_id"] = json!(id);
        }
        self.chat_record(actor, &resource, details).await;
        self.chat_enqueue(actor, to, message.id).await?;
        Ok(message)
    }

    /// Mark the conversation read up to and including `upto`. Returns what
    /// is still unread. Never makes a message unread.
    pub async fn team_chat_mark_read(
        &self,
        actor: &Actor,
        employee: EmployeeId,
        upto: MessageId,
    ) -> CoreResult<u64> {
        let to = self.chat_employee(actor, employee).await?;
        let me = speaker(actor)?;
        let channel = self
            .comms
            .find_direct_channel(me, employee.into())
            .await?
            .ok_or_else(|| CoreError::not_found("message", upto))?;
        let before = self.comms.unread_count(channel.id, me).await?;
        self.comms.mark_read(channel.id, me, Some(upto)).await?;
        let unread = self.comms.unread_count(channel.id, me).await?;
        if unread != before {
            self.publish_unread(&to, channel.id, unread);
        }
        Ok(unread)
    }

    fn publish_unread(&self, to: &Employee, channel: ChannelId, unread: u64) {
        self.bus.publish(Event::new(
            EventKind::MessagesRead,
            format!("Unread messages from {}: {unread}", to.name),
            json!({
                "company_id": to.company_id, "employee_id": to.id,
                "channel_id": channel, "unread": unread,
            }),
        ));
    }

    /// Announce changes in people's direct conversations with employees on the bus,
    /// whoever wrote: this module or an employee's tool. Ids only.
    pub(crate) fn spawn_message_events(&self) {
        let mut rx = self.comms.subscribe();
        let core = self.clone();
        tokio::spawn(async move {
            loop {
                let (kind, change, channel, message) = match rx.recv().await {
                    Ok(CommsEvent::MessagePosted(m)) => {
                        (EventKind::MessagePosted, "posted", m.channel_id, m.id)
                    }
                    Ok(CommsEvent::MessageEdited(m)) => {
                        (EventKind::MessageUpdated, "edited", m.channel_id, m.id)
                    }
                    Ok(CommsEvent::MessageDeleted {
                        channel_id,
                        message_id,
                    }) => (EventKind::MessageUpdated, "deleted", channel_id, message_id),
                    Ok(_) => continue,
                    Err(RecvError::Lagged(missed)) => {
                        tracing::warn!(missed, "message events lagged; asking screens to re-read");
                        core.bus.publish(Event::new(
                            EventKind::MessageUpdated,
                            "Messages changed",
                            json!({ "change": "many" }),
                        ));
                        continue;
                    }
                    Err(RecvError::Closed) => break,
                };
                if let Err(e) = core.announce_message(kind, change, channel, message).await {
                    tracing::warn!(error = %e, message = %message, "a message could not be announced");
                }
            }
        });
    }

    async fn announce_message(
        &self,
        kind: EventKind,
        change: &str,
        channel: ChannelId,
        message: MessageId,
    ) -> CoreResult<()> {
        let members = self.comms.members(channel).await?;
        let with_person = members.iter().any(|m| m.participant.is_human());
        let employee = members.iter().find_map(|m| m.participant.employee_id());
        let is_direct = self.comms.channel(channel).await?.kind == aai_comms::ChannelKind::Direct;
        let (true, true, Some(employee)) = (with_person, is_direct, employee) else {
            return Ok(());
        };
        let e = self.org.get_employee(employee).await?;
        let summary = match change {
            "posted" => format!("New message in the conversation with {}", e.name),
            _ => format!("A message in the conversation with {} was {change}", e.name),
        };
        self.bus.publish(Event::new(
            kind,
            summary,
            json!({
                "company_id": e.company_id, "employee_id": employee,
                "channel_id": channel, "message_id": message, "change": change,
            }),
        ));
        Ok(())
    }
}

/// Every status of a run that has not ended.
const UNFINISHED: &[AgentStatus] = &[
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

/// What the audit keeps of a chat text: its length only. No words and no
/// hash: an unsalted hash of a short message can be checked against guesses.
fn text_facts(body: &str) -> serde_json::Value {
    json!({ "chars": body.trim().chars().count() })
}

/// After a failed first try, how long to wait before each further try to put
/// a chat change on record. Then the owner is told; it never tries forever.
const RECORD_RETRIES: [std::time::Duration; 4] = [
    std::time::Duration::from_secs(1),
    std::time::Duration::from_secs(5),
    std::time::Duration::from_secs(30),
    std::time::Duration::from_secs(120),
];

/// Try `attempt` again after each of `waits` until it works. The last error
/// when none did.
async fn retried<E, F, Fut>(waits: &[std::time::Duration], mut attempt: F) -> Result<(), E>
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = Result<(), E>>,
{
    let mut last = attempt().await;
    for wait in waits {
        if last.is_ok() {
            break;
        }
        tokio::time::sleep(*wait).await;
        last = attempt().await;
    }
    last
}

impl AppCore {
    /// Put a change to the chat on record once it is made, so a refused one
    /// is never recorded as done. The check before it records refusals.
    ///
    /// When the audit cannot be written, it is tried again in the background
    /// a few times; if it still fails, the owner gets a notice.
    async fn chat_record(&self, actor: &Actor, resource: &Resource, details: serde_json::Value) {
        let entry = AuditEntry::new(
            actor,
            Action::EmployeeMessage,
            resource,
            AuditOutcome::Allowed,
        )
        .with_details(details);
        let Err(e) = self.security.audit().record(entry.clone()).await else {
            return;
        };
        tracing::warn!(error = %e, "a chat change could not be put on record yet; trying again");
        let core = self.clone();
        tokio::spawn(async move {
            let audit = core.security.audit();
            let tried = retried(&RECORD_RETRIES, || async {
                audit.record(entry.clone()).await.map(|_| ())
            })
            .await;
            if let Err(e) = tried {
                tracing::error!(error = %e, "a chat change was made but could not be recorded in the audit trail");
                core.tell_not_recorded(&entry, &e.to_string()).await;
            }
        });
    }

    /// Tell the owner that a chat change is missing from the audit trail.
    async fn tell_not_recorded(&self, entry: &AuditEntry, why: &str) {
        let what = entry.details["change"].as_str().unwrap_or("change");
        let message = entry.details["message_id"].as_str().unwrap_or("unknown");
        let note = NewNotification::new(
            NotificationKind::SystemNotice,
            Severity::Warning,
            "A chat message is missing from the audit trail",
        )
        .body(format!(
            "A chat message was {}, but the app could not write that down in the audit trail after several tries: {why}. Message: {message}. Check Settings > Security; the message itself is in the chat.",
            match what {
                "send" => "sent",
                "edit" => "changed",
                "remove" => "removed",
                _ => "changed",
            }
        ))
        .dedupe_key(format!("chat-audit:{message}:{what}"));
        if let Err(e) = self.notifications.notify(note).await {
            tracing::error!(error = %e, "could not tell the owner that a chat change is not on record");
        }
    }
}

fn chat_resource(company: CompanyId, employee: Option<EmployeeId>) -> Resource {
    Resource::Employee { company, employee }
}

fn run_activity(run: &Run, executing: bool) -> ChatActivity {
    let presence = if executing {
        ChatPresence::Working
    } else {
        match run.status {
            AgentStatus::WaitingForApproval | AgentStatus::Blocked => ChatPresence::WaitingForYou,
            _ => ChatPresence::OnHold,
        }
    };
    ChatActivity {
        presence,
        reason: run
            .state
            .status_reason
            .clone()
            .filter(|_| presence != ChatPresence::Working),
        run_id: Some(run.id),
        task_id: run.task_id,
    }
}

#[cfg(test)]
mod record_tests {
    use super::retried;
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::time::Duration;

    #[tokio::test]
    async fn tries_again_a_few_times_and_then_stops() {
        let tries = AtomicU32::new(0);
        let waits = [Duration::from_millis(1); 3];
        let r: Result<(), &str> = retried(&waits, || async {
            tries.fetch_add(1, Ordering::SeqCst);
            Err("locked")
        })
        .await;
        assert_eq!(r, Err("locked"));
        assert_eq!(
            tries.load(Ordering::SeqCst),
            4,
            "the first try and one per wait"
        );

        tries.store(0, Ordering::SeqCst);
        let r: Result<(), &str> = retried(&waits, || async {
            match tries.fetch_add(1, Ordering::SeqCst) {
                0 => Err("locked"),
                _ => Ok(()),
            }
        })
        .await;
        assert_eq!(r, Ok(()));
        assert_eq!(
            tries.load(Ordering::SeqCst),
            2,
            "no more tries once it worked"
        );
    }
}
