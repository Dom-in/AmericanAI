//! An owner's message gets an answer.
//!
//! Every message the owner posts is recorded as *waiting* and taken up by
//! [`AppCore::chat_pump`], one employee at a time:
//!
//! * an employee who is working on a task right now gets it as an owner note
//!   (`aai-runtime` notes), read at the next step;
//! * an unfinished reply is continued with it;
//! * otherwise one reply run starts. It is a normal task of the employee
//!   (kind [`CHAT_REPLY_KIND`]), so dispatch, grants, pauses, wake rules,
//!   budgets, the loop breaker, routing and the emergency stop apply to it
//!   exactly as to any other work. Its answer is posted in the chat.
//!
//! Messages sent close together are taken up together, and one message
//! starts at most one run. Only the owner's messages get here: nothing an
//! employee writes starts anything.
//!
//! A message that may not go out is *held* with the reason and goes out only
//! when a person presses Send ([`AppCore::team_chat_send_held`]): the
//! emergency stop, a pause or the owner's own Stop never turn into a run
//! later by themselves. A message that only has to wait its turn keeps
//! waiting and is tried again when work ends.
//!
//! Message text reaches the model as an owner note, which says that it
//! changes no permission, budget or approval; no code path here reads a
//! message as a decision.

use super::context::cut;
use super::speaker;
use super::store::{
    ChatStore, Delivery, HoldCause, Pending, ReplyPath, ReplyRow, ReplyState, RunRow, Why, moved,
};
use crate::AppCore;
use crate::change_audit::ChangeRecord;
use aai_comms::{CommsError, NewMessage, Participant};
use aai_core::id::{EmployeeId, MessageId, TaskId};
use aai_core::{CoreError, CoreResult, Event, EventKind, RefusalCode};
use aai_org::Employee;
use aai_runtime::{AgentStatus, NewNote, NoteChannel};
use aai_security::{Action, Actor};
use aai_tasks::{NewTask, TaskStatus};
use aai_workforce::LaunchWait;
use serde_json::json;
use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// `TaskSpec::kind` of the task behind a reply.
pub const CHAT_REPLY_KIND: &str = "chat_reply";
/// Setting: may a message start a run of an employee who is not working?
const SETTING_WAKE: &str = "team_chat.wake_idle";
/// Messages sent within this time of each other are answered together.
const GATHER: Duration = Duration::from_millis(1200);
/// Longest answer posted; the run keeps the whole text.
const MAX_ANSWER_CHARS: usize = 30_000;

fn stopped() -> Why {
    Why::new(HoldCause::EmergencyStop, "the emergency stop is on")
}

/// Why held messages were not sent on when the owner asked for it.
fn not_sent(why: &Why) -> CoreError {
    let message = format!("not sent: {}", why.detail);
    match why.cause {
        HoldCause::EmergencyStop => crate::stop_refusal(&message),
        _ => CoreError::Conflict(message),
    }
}

fn not_woken() -> Why {
    Why::new(
        HoldCause::WakesOff,
        "starting employees from the chat is switched off",
    )
}

/// Live state of the replies. Never held across an await, except the
/// per-employee turn.
#[derive(Clone, Default)]
pub(crate) struct ChatState {
    turns: Arc<Mutex<HashMap<EmployeeId, Arc<tokio::sync::Mutex<()>>>>>,
    /// Answers of external agent programs under way.
    pub(super) cli: super::cli::CliReplies,
    /// Tasks whose work ended and whose reply and messages are not settled yet.
    settling: Arc<Mutex<HashMap<TaskId, usize>>>,
}

/// Work on a task ended and its reply is being settled, until this is dropped.
pub(crate) struct Settling {
    tasks: Arc<Mutex<HashMap<TaskId, usize>>>,
    task: TaskId,
}

impl Drop for Settling {
    fn drop(&mut self) {
        let mut tasks = self.tasks.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(n) = tasks.get_mut(&self.task) {
            *n -= 1;
            if *n == 0 {
                tasks.remove(&self.task);
            }
        }
    }
}

impl ChatState {
    /// Whoever holds this decides about the employee's messages.
    pub(super) fn turn(&self, employee: EmployeeId) -> Arc<tokio::sync::Mutex<()>> {
        let mut turns = self.turns.lock().unwrap_or_else(|p| p.into_inner());
        turns.entry(employee).or_default().clone()
    }
}

/// How a run stands or ended, from its recorded status only.
pub(super) fn state_of_run(run: &RunRow, executing: bool) -> (ReplyState, Option<String>) {
    if executing {
        return (ReplyState::Working, None);
    }
    let why = |fallback: &str| Some(run.reason.clone().unwrap_or_else(|| fallback.into()));
    match run.status {
        AgentStatus::Completed => (ReplyState::Done, None),
        AgentStatus::Failed => (ReplyState::Stopped, why("the run failed")),
        AgentStatus::Paused => (ReplyState::Stopped, why("paused")),
        AgentStatus::WaitingForApproval => (
            ReplyState::Waiting,
            why("an action waits for your decision"),
        ),
        AgentStatus::Blocked => (ReplyState::Waiting, why("blocked; it needs your help")),
        AgentStatus::WaitingForResources => (ReplyState::Waiting, why("no model is available")),
        _ => (ReplyState::Stopped, why("interrupted")),
    }
}

impl AppCore {
    pub(crate) fn chat_settling(&self, task: TaskId) -> Settling {
        let tasks = self.chat.settling.clone();
        *tasks
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .entry(task)
            .or_default() += 1;
        Settling { tasks, task }
    }

    /// Whether the reply of `task` still changes: its work runs, or ended and
    /// what was not read is being put back.
    pub(super) fn reply_moving(&self, task: TaskId) -> bool {
        let settling = &self.chat.settling;
        self.is_task_running(task)
            || settling
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .contains_key(&task)
    }

    pub(super) fn chat_store(&self) -> ChatStore {
        ChatStore::new(self.db.pool().clone())
    }

    /// Whether a message starts a run of an employee who is not working.
    pub async fn team_chat_wakes(&self) -> CoreResult<bool> {
        Ok(self
            .db
            .settings()
            .get::<bool>(SETTING_WAKE)
            .await?
            .unwrap_or(true))
    }

    /// Change it. A person who may change settings only; audited.
    pub async fn set_team_chat_wakes(&self, actor: &Actor, on: bool) -> CoreResult<()> {
        self.security
            .require_and_record(
                actor,
                Action::SettingsChange,
                &aai_security::Resource::App,
                json!({ "setting": SETTING_WAKE, "value": on }),
            )
            .await?;
        self.db.settings().set(SETTING_WAKE, &on).await?;
        Ok(())
    }

    /// A message the owner just posted: record it and take it up shortly.
    pub(super) async fn chat_enqueue(
        &self,
        actor: &Actor,
        to: &Employee,
        message: MessageId,
    ) -> CoreResult<()> {
        let person = actor.human().ok_or_else(|| {
            CoreError::PermissionDenied("only a signed-in person can write in the chat".into())
        })?;
        self.chat_store()
            .add(
                message,
                to.id,
                to.company_id,
                speaker(actor)?,
                &format!("user {}", person.user_id()),
                self.person_label(actor).await?.as_deref(),
            )
            .await?;
        self.chat_changed(to.id);
        let core = self.clone();
        let employee = to.id;
        tokio::spawn(async move {
            tokio::time::sleep(GATHER).await;
            core.chat_pump(employee).await;
        });
        Ok(())
    }

    /// Send the person's own messages that are held, as they ask now. Returns how
    /// many. Refused with the reason while they still may not go out.
    pub async fn team_chat_send_held(
        &self,
        actor: &Actor,
        employee: EmployeeId,
    ) -> CoreResult<usize> {
        let to = self.chat_employee(actor, employee).await?;
        let count = {
            let turn = self.chat.turn(employee);
            let _turn = turn.lock().await;
            if let Some(why) = self.chat_hold_reason(&to).await? {
                return Err(not_sent(&why));
            }
            let store = self.chat_store();
            let me = speaker(actor)?;
            let mut held = store.pending(employee, Delivery::Held).await?;
            held.retain(|m| m.author == me);
            store
                .put_back(&held, Delivery::Held, Delivery::Waiting, None)
                .await?;
            // The emergency stop takes no turn lock, so it may have come
            // between the check above and the put-back, after its own hold
            // of what was waiting. Asked again now, a stop (or anything else
            // that holds) keeps them held with its reason.
            if let Some(why) = self.chat_hold_reason(&to).await? {
                store.hold(&held, Delivery::Waiting, &why).await?;
                self.chat_changed(employee);
                return Err(not_sent(&why));
            }
            let ids: Vec<_> = held.iter().map(|m| m.message_id).collect();
            if !ids.is_empty() {
                self.record_change(
                    actor,
                    ChangeRecord::new("employee.message.send_held", "employee")
                        .id(employee)
                        .company(to.company_id)
                        .details(json!({ "message_ids": ids })),
                )
                .await;
            }
            held.len()
        };
        self.chat_pump_asked(employee, true).await;
        Ok(count)
    }

    /// Stop the reply to this person. What was not read yet is held.
    pub async fn team_chat_stop(&self, actor: &Actor, employee: EmployeeId) -> CoreResult<()> {
        self.chat_employee(actor, employee).await?;
        if self.chat.cli.stop(employee, speaker(actor)?) {
            return Ok(());
        }
        let reply = self
            .chat_store()
            .open_reply(employee, speaker(actor)?)
            .await?;
        let Some(task) = reply.as_ref().and_then(|r| r.task_id) else {
            return Err(CoreError::Conflict("no reply is in progress".into()));
        };
        let running = self.is_task_running(task);
        match reply.and_then(|r| r.run) {
            Some(run) if running => self.stop_run(run.id).await,
            None if running => {
                self.request_stop_before_run(task);
                Ok(())
            }
            // Nothing runs, so there is nothing to stop: say what it waits for.
            Some(run) => Err(CoreError::Conflict(match run.status {
                AgentStatus::WaitingForApproval => "nothing is running: the answer waits for your \
                    decision on an action. Deny it on its card to end the answer"
                    .into(),
                AgentStatus::WaitingForResources => {
                    "nothing is running: the answer waits until an \
                    AI model is free and then goes on by itself"
                        .into()
                }
                _ => "no reply is in progress".into(),
            })),
            None => Err(CoreError::Conflict("no reply is in progress".into())),
        }
    }

    /// Why messages to this employee may not go out now, if they may not.
    async fn chat_hold_reason(&self, e: &Employee) -> CoreResult<Option<Why>> {
        if self.is_stopped() {
            return Ok(Some(stopped()));
        }
        if !e.is_employed() {
            let left = format!("{} no longer works here", e.name);
            return Ok(Some(Why::new(HoldCause::Left, left)));
        }
        if e.status == aai_org::EmploymentStatus::Suspended {
            let why = format!("{} is suspended", e.name);
            return Ok(Some(Why::new(HoldCause::Suspended, why)));
        }
        if let Err(why) = self.ensure_company_running(e.company_id).await {
            return Ok(Some(Why::new(HoldCause::CompanyStopped, reason_of(&why))));
        }
        Ok(self.org.is_paused(e.id).await?.map(|p| {
            let text = aai_workforce::PauseHold::Paused(p).describe();
            Why::new(HoldCause::Paused, text)
        }))
    }

    /// Take up what waits for `employee`. A failure leaves the messages
    /// waiting with the reason; they are never dropped.
    ///
    /// Boxed: it starts a worker, whose worker calls it again when it ends.
    pub(crate) fn chat_pump(
        &self,
        employee: EmployeeId,
    ) -> Pin<Box<dyn Future<Output = ()> + Send + '_>> {
        self.chat_pump_asked(employee, false)
    }

    /// `asked`: the owner pressed Send just now, so an idle employee may be
    /// started even when messages alone do not start one.
    fn chat_pump_asked(
        &self,
        employee: EmployeeId,
        asked: bool,
    ) -> Pin<Box<dyn Future<Output = ()> + Send + '_>> {
        Box::pin(async move {
            let turn = self.chat.turn(employee);
            let _turn = turn.lock().await;
            let took = self.chat_take_up(employee, asked).await;
            if let Err(e) = &took
                && moved(e)
            {
                // A message was held or removed meanwhile: nothing was handed
                // over, and what still waits is taken up afresh.
                self.chat_pump_later(employee);
            } else if let Err(e) = took {
                tracing::error!(employee = %employee, error = %e, "messages to an employee could not be sent on");
                let store = self.chat_store();
                let waiting = store.pending(employee, Delivery::Waiting).await;
                let held = match waiting {
                    Ok(w) => {
                        store
                            .hold(
                                &w,
                                Delivery::Waiting,
                                &Why::new(HoldCause::Failed, reason_of(&e)),
                            )
                            .await
                    }
                    Err(e) => Err(e),
                };
                if let Err(e) = held {
                    tracing::error!(employee = %employee, error = %e, "the failure could not be noted on the messages");
                }
            }
            self.chat_changed(employee);
        })
    }

    async fn chat_take_up(&self, employee: EmployeeId, asked: bool) -> CoreResult<()> {
        let store = self.chat_store();
        let waiting = store.pending(employee, Delivery::Waiting).await?;
        if waiting.is_empty() {
            return Ok(());
        }
        let e = self.org.get_employee(employee).await?;
        if let Some(why) = self.chat_hold_reason(&e).await? {
            return store
                .put_back(&waiting, Delivery::Waiting, Delivery::Held, Some(&why))
                .await;
        }
        let cli = crate::ext_agents::staffed_on(&self.db, employee)
            .await?
            .is_some();
        // Each person gets an answer of their own, in their conversation.
        let mut people: Vec<Vec<Pending>> = Vec::new();
        for m in waiting {
            match people.iter_mut().find(|g| g[0].author == m.author) {
                Some(g) => g.push(m),
                None => people.push(vec![m]),
            }
        }
        for messages in people {
            self.chat_take_up_from(&e, messages[0].author, messages, cli, asked)
                .await?;
        }
        Ok(())
    }

    /// Take up the messages of one person.
    async fn chat_take_up_from(
        &self,
        e: &Employee,
        author: Participant,
        waiting: Vec<Pending>,
        cli: bool,
        asked: bool,
    ) -> CoreResult<()> {
        let store = self.chat_store();
        let wait = |why: String| {
            let (store, waiting) = (store.clone(), waiting.clone());
            let why = Why::new(HoldCause::Busy, why);
            async move {
                store
                    .put_back(&waiting, Delivery::Waiting, Delivery::Waiting, Some(&why))
                    .await
            }
        };
        let working = self
            .work_running()
            .into_iter()
            .find(|w| w.employee_id == Some(e.id));
        if let Some(w) = working {
            let reply = store.reply_of_task(w.task_id).await?;
            return match &reply {
                // At the next step of the answer they are writing.
                Some(r) if r.with == author && !cli => {
                    self.chat_hand_over(&waiting, w.task_id, Some(&r.id), None)
                        .await
                }
                // Whose answer it is stays between those two.
                Some(_) => wait("waits until another answer is finished".into()).await,
                // Their program takes no input while it runs. And only the
                // owner's messages go into work that is not a reply.
                None if cli || author != Participant::Owner => {
                    wait(format!("waits until the work on \"{}\" ends", w.task_title)).await
                }
                None => self.chat_hand_over(&waiting, w.task_id, None, None).await,
            };
        }
        if cli {
            if !asked && !self.team_chat_wakes().await? {
                return store.hold(&waiting, Delivery::Waiting, &not_woken()).await;
            }
            return self.start_cli_reply(e, author, waiting).await;
        }
        match self.open_engine_reply(e.id, author).await? {
            Some(reply) => self.continue_reply(&reply, waiting).await,
            None if !asked && !self.team_chat_wakes().await? => {
                store.hold(&waiting, Delivery::Waiting, &not_woken()).await
            }
            None => self.start_engine_reply(e, author, waiting).await,
        }
    }

    /// The employee's unfinished reply to `with` on the engine. One whose task was
    /// closed meanwhile has ended, and is recorded so.
    async fn open_engine_reply(
        &self,
        employee: EmployeeId,
        with: Participant,
    ) -> CoreResult<Option<ReplyRow>> {
        let store = self.chat_store();
        while let Some(reply) = store.open_reply(employee, with).await? {
            let Some(task) = reply.task_id else {
                return Ok(None);
            };
            let closed = match self.tasks.get_task(task).await {
                Ok(t) => t.status.is_terminal() || t.status == TaskStatus::Failed,
                Err(aai_tasks::TaskError::NotFound { .. }) => true,
                Err(e) => return Err(e.into()),
            };
            if !closed || self.is_task_running(task) {
                return Ok(Some(reply));
            }
            store
                .set_reply(
                    &reply.id,
                    ReplyState::Stopped,
                    Some("its task was closed"),
                    None,
                )
                .await?;
        }
        Ok(None)
    }

    /// Give messages to a task as owner notes; a run reads them at its next step.
    async fn chat_hand_over(
        &self,
        messages: &[Pending],
        task: TaskId,
        reply: Option<&str>,
        why: Option<&Why>,
    ) -> CoreResult<()> {
        // No run is named: a note of a task outlives any one run of it.
        let notes: Vec<_> = messages
            .iter()
            .map(|m| {
                let new = NewNote {
                    task_id: Some(task),
                    run_id: None,
                    body: note_body(&m.body, reply.is_some()),
                    sent_by: m.sent_by.clone(),
                    sender: m.sender.clone(),
                    channel: NoteChannel::Chat,
                };
                (m.message_id, new)
            })
            .collect();
        self.chat_store().hand_over(&notes, task, reply, why).await
    }

    /// Take back the messages of `task` that no run has read. A note read in
    /// the meantime stays read.
    async fn chat_reclaim(&self, task: TaskId, to: Delivery, why: Option<&Why>) -> CoreResult<()> {
        let store = self.chat_store();
        // All in one step: a note is never gone while its message still counts as with the run.
        let unread = store.unread_in(task).await?;
        store.take_back_notes(&unread, to, why).await?;
        Ok(())
    }

    async fn continue_reply(&self, reply: &ReplyRow, waiting: Vec<Pending>) -> CoreResult<()> {
        let Some(task) = reply.task_id else {
            return Err(CoreError::Internal("a reply has no task".into()));
        };
        // A held action is decided with its own buttons, never by a message.
        // Nor is a question answered by one: its card sends the answer.
        let (undecided, asks) = match self.dispatcher.open_run(task).await? {
            Some(run) if run.status == AgentStatus::WaitingForApproval => (
                self.dispatcher.launch_wait(&run).await? == LaunchWait::Unanswered,
                crate::questions::waits_for_answer(&run),
            ),
            _ => (false, false),
        };
        let why = undecided.then(|| match asks {
            true => Why::new(HoldCause::Question, "answer the question first"),
            false => Why::new(
                HoldCause::Approval,
                "an action waits for your decision first",
            ),
        });
        self.chat_hand_over(&waiting, task, Some(&reply.id), why.as_ref())
            .await?;
        if undecided {
            return Ok(());
        }
        if let Err(e) = self.start_task_work(task).await {
            self.chat_not_started(task, &e).await?;
        }
        Ok(())
    }

    async fn start_engine_reply(
        &self,
        e: &Employee,
        with: Participant,
        waiting: Vec<Pending>,
    ) -> CoreResult<()> {
        let store = self.chat_store();
        let tasks = self.owner_tasks();
        // The title is on the board: it says nothing of what was written.
        let mut new = NewTask::new(e.company_id, "Answer a message in the chat");
        new.description = reply_brief(&waiting);
        new.status = Some(TaskStatus::Ready);
        new.spec.kind = Some(CHAT_REPLY_KIND.into());
        let task = tasks.create_task(new).await?.id;
        let started = async {
            tasks.assign(task, e.id).await?;
            let reply = store
                .add_reply(e.id, e.company_id, with, ReplyPath::Engine, Some(task))
                .await?;
            self.chat_hand_over(&waiting, task, Some(&reply), None)
                .await?;
            self.start_task_work(task).await
        }
        .await;
        let Err(error) = started else {
            return Ok(());
        };
        // Nothing ran: the messages go back and the empty task goes away.
        self.chat_not_started(task, &error).await?;
        if let Some(reply) = store.reply_of_task(task).await? {
            store.drop_reply(&reply.id).await?;
        }
        self.work.release_held(task);
        tasks.cancel(task, "The reply did not start").await?;
        // What still waits is looked at again.
        if moved(&error) {
            return Err(error);
        }
        Ok(())
    }

    /// A start was refused: a conflict (someone is working, a limit is
    /// reached) passes by itself, anything else needs a person.
    async fn chat_not_started(&self, task: TaskId, e: &CoreError) -> CoreResult<()> {
        let to = match e.code() {
            "conflict" => Delivery::Waiting,
            _ => Delivery::Held,
        };
        let cause = match (e.refusal().map(|r| r.code), to) {
            (Some(RefusalCode::EmergencyStop), _) => HoldCause::EmergencyStop,
            (Some(RefusalCode::CompanyStopped), _) => HoldCause::CompanyStopped,
            (Some(RefusalCode::CompanyFull), _) => HoldCause::CompanyLimit,
            (
                Some(
                    RefusalCode::CompanyPaused
                    | RefusalCode::DepartmentPaused
                    | RefusalCode::EmployeePaused,
                ),
                _,
            ) => HoldCause::Paused,
            (_, Delivery::Waiting) => HoldCause::Busy,
            _ => HoldCause::Failed,
        };
        let why = Why::new(cause, reason_of(e));
        self.chat_reclaim(task, to, Some(&why)).await
    }

    /// Work on `task` ended, in whatever state: post the answer if it was a
    /// reply, take back what was not read, and take up what waits.
    ///
    /// Boxed: see [`Self::chat_pump`].
    pub(crate) fn chat_work_ended(
        &self,
        task: TaskId,
        employee: Option<EmployeeId>,
        settling: Settling,
    ) -> Pin<Box<dyn Future<Output = ()> + Send + '_>> {
        Box::pin(async move {
            if let Some(employee) = employee {
                let turn = self.chat.turn(employee);
                let _turn = turn.lock().await;
                if let Err(e) = self.chat_settle(task).await {
                    tracing::error!(task = %task, error = %e, "a chat reply could not be settled");
                }
                drop(settling);
                self.chat_changed(employee);
            }
            self.chat_pump_waiting().await;
        })
    }

    /// Take up every message that waits: whatever it waited for may have ended.
    pub(super) async fn chat_pump_waiting(&self) {
        match self.chat_store().employees_waiting().await {
            Ok(waiting) => {
                for e in waiting {
                    self.chat_pump(e).await;
                }
            }
            Err(e) => tracing::error!(error = %e, "waiting messages could not be read"),
        }
    }

    async fn chat_settle(&self, task: TaskId) -> CoreResult<()> {
        let store = self.chat_store();
        let reply = store.reply_of_task(task).await?;
        let run = match self.engine.store().list_for_task(task).await?.pop() {
            Some(run) => run,
            None => {
                // The work broke before a run existed.
                let why = self.chat_work_error(task);
                if let Some(r) = reply {
                    store
                        .set_reply(&r.id, ReplyState::Stopped, Some(&why), None)
                        .await?;
                }
                let why = Why::new(HoldCause::Failed, why);
                return self.chat_reclaim(task, Delivery::Held, Some(&why)).await;
            }
        };
        if self.is_task_running(task) {
            // Already continued: that activation settles it.
            return Ok(());
        }
        let row = RunRow {
            id: run.id,
            status: run.status,
            reason: run.state.status_reason.clone(),
            model: None,
            steps: run.state.steps,
        };
        let (state, reason) = state_of_run(&row, false);
        let why = reason
            .as_ref()
            .map(|text| Why::new(cause_of_run(&run), text.clone()));
        let why = why.as_ref();
        // First the messages, then the reply: whoever sees it ended sees
        // what became of them.
        let messages = match run.status {
            // They are read when the run goes on: after the decision, or
            // when a model is available again.
            AgentStatus::WaitingForApproval | AgentStatus::WaitingForResources => {
                let reply = reply.as_ref().map(|r| r.id.as_str());
                store.still_in_run(task, reply, why).await
            }
            // Sent just as the run finished: they get a reply of their own.
            AgentStatus::Completed => self.chat_reclaim(task, Delivery::Waiting, None).await,
            // Stopped or paused by a person: nothing goes out by itself.
            AgentStatus::Paused => {
                let with = reply.as_ref().map(|r| r.with);
                self.chat_hold_all(task, run.employee_id, with, why).await
            }
            // Sending them on by itself could repeat the failure without end.
            _ => self.chat_reclaim(task, Delivery::Held, why).await,
        };
        if let Some(r) = &reply
            && (r.state.is_open() || (state == ReplyState::Done && r.message_id.is_none()))
        {
            let answer = run.state.result.as_deref().unwrap_or_default().trim();
            let (reason, message) = match state {
                ReplyState::Done if answer.is_empty() => {
                    (Some("finished without a written answer".to_string()), None)
                }
                ReplyState::Done => self.post_answer(r.employee_id, r.with, answer).await?,
                _ => (reason.clone(), None),
            };
            store
                .set_reply(&r.id, state, reason.as_deref(), message)
                .await?;
        }
        messages
    }

    /// Hold what a stopped run did not read, and what waits behind it.
    async fn chat_hold_all(
        &self,
        task: TaskId,
        employee: EmployeeId,
        with: Option<Participant>,
        why: Option<&Why>,
    ) -> CoreResult<()> {
        let store = self.chat_store();
        self.chat_reclaim(task, Delivery::Held, why).await?;
        let mut waiting = store.pending(employee, Delivery::Waiting).await?;
        if let Some(with) = with {
            waiting.retain(|m| m.author == with);
        }
        store
            .put_back(&waiting, Delivery::Waiting, Delivery::Held, why)
            .await
    }

    fn chat_work_error(&self, task: TaskId) -> String {
        self.work_error(task)
            .map(|e| e.message)
            .unwrap_or_else(|| "the work could not be started".into())
    }

    /// Post the answer as the employee. Returns why it is missing, if it is.
    pub(super) async fn post_answer(
        &self,
        employee: EmployeeId,
        with: Participant,
        answer: &str,
    ) -> CoreResult<(Option<String>, Option<MessageId>)> {
        let me = Participant::from(employee);
        let channel = self.comms.direct_channel(me, with).await?;
        let body = cut(answer, MAX_ANSWER_CHARS);
        match self
            .comms
            .post(NewMessage::chat(channel.id, me, body))
            .await
        {
            Ok(m) => Ok((None, Some(m.id))),
            // The employee sent these very words with its message tool.
            Err(CommsError::DuplicateMessage { .. }) => Ok((None, None)),
            Err(CommsError::RateLimited { .. }) => Ok((
                Some("the answer was not posted: too many messages in a short time; it is in the run".into()),
                None,
            )),
            Err(e) => Err(e.into()),
        }
    }

    /// The emergency stop is on: nothing that has not been read goes out by
    /// itself any more, also not when the stop is released.
    pub(crate) async fn chat_hold_everything(&self) -> bool {
        // Waiting messages first: a hand-over that read them before the stop
        // finds them held and undoes itself, and one that finished before is
        // in the notes taken back next. No employee's turn is waited for, so
        // the stop never waits on work in progress.
        let held = async {
            let store = self.chat_store();
            let employees = store.hold_all(&stopped()).await?;
            for task in store.tasks_with_unread().await? {
                self.chat_reclaim(task, Delivery::Held, Some(&stopped()))
                    .await?;
            }
            Ok::<_, CoreError>(employees)
        }
        .await;
        match held {
            Ok(employees) => {
                employees.into_iter().for_each(|e| self.chat_changed(e));
                true
            }
            // The stop itself is in force: nothing can start either way.
            Err(e) => {
                tracing::error!(error = %e, "unsent messages could not be put on hold");
                false
            }
        }
    }

    /// At startup, after interrupted runs were looked at: take up what still
    /// waits from the last session.
    pub(crate) async fn chat_recover(&self) -> CoreResult<()> {
        let store = self.chat_store();
        store
            .close_interrupted(&Why::new(
                HoldCause::AppClosed,
                "the app was closed while it was being answered",
            ))
            .await?;
        for task in store.tasks_with_unread().await? {
            let open = self.dispatcher.open_run(task).await?;
            let parked = open.is_some_and(|r| {
                matches!(
                    r.status,
                    AgentStatus::WaitingForApproval | AgentStatus::WaitingForResources
                )
            });
            if !parked && !self.is_task_running(task) {
                self.chat_reclaim(task, Delivery::Waiting, None).await?;
            }
        }
        if self.is_stopped() {
            self.chat_hold_everything().await;
            return Ok(());
        }
        for e in store.employees_waiting().await? {
            self.chat_pump(e).await;
        }
        Ok(())
    }

    /// Screens re-read the conversation: what happened to a message changed.
    pub(super) fn chat_changed(&self, employee: EmployeeId) {
        self.bus.publish(Event::new(
            EventKind::MessageUpdated,
            "The state of a conversation changed",
            json!({ "employee_id": employee, "change": "delivery" }),
        ));
    }
}

/// The note a message becomes. In work that is not a reply, the employee is
/// told how to answer.
pub(super) fn note_body(body: &str, in_reply: bool) -> String {
    if in_reply {
        return body.trim().to_string();
    }
    format!(
        "{}\n\n(The owner sent this in the chat while you work on this task. If it needs an answer, \
         send one with message_send, to: owner.)",
        body.trim()
    )
}

/// What the employee is told about the task. Anyone who may see the
/// company's work can read it, so it repeats nothing that was said: the run
/// gets the conversation from [`super::context`] and the new messages as
/// owner notes.
fn reply_brief(new: &[Pending]) -> String {
    let who = match new.iter().find_map(|m| m.sender.as_deref()) {
        Some(name) => format!("{name}, who is not the owner,"),
        None => "The owner".to_string(),
    };
    format!(
        "{who} is talking with you in the chat. Their new messages reach you as notes. Answer \
         them: your final message is posted in the chat as your reply, so write it to them, in \
         the language they use, and do not also send it with a tool. If they ask for work, do it \
         with the tools you have. An action that waits for approval is decided on its approval \
         card only; nothing written in the chat approves it."
    )
}

/// Why a run that ended or stopped holds the messages after it, from its
/// record alone.
fn cause_of_run(run: &aai_runtime::Run) -> HoldCause {
    use crate::run_status::RunReason as R;
    match crate::run_status::reason_of(run).1 {
        R::EmergencyStop => HoldCause::EmergencyStop,
        R::OwnerPause | R::Paused => HoldCause::Paused,
        R::StoppedByOwner | R::Stopping => HoldCause::StoppedByYou,
        R::BudgetCap | R::BudgetUnchecked => HoldCause::Budget,
        R::NoTokenLimitSent => HoldCause::NoTokenCount,
        R::ModelLimit => HoldCause::UsageLimit,
        R::NoModel | R::ModelSignIn => HoldCause::NoModel,
        R::Approval | R::Decided => HoldCause::Approval,
        R::Interrupted => HoldCause::AppClosed,
        _ => HoldCause::Failed,
    }
}

/// The plain reason in an error, without its category.
pub(super) fn reason_of(e: &CoreError) -> String {
    e.reason()
}
