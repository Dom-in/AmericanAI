//! Answers from employees who work through an external agent program
//! (`crate::cli_chat`).
//!
//! There is no task and no engine run behind such an answer: the program
//! takes the conversation and writes text, without tools. Its state is kept
//! in `chat_replies`, and from how the program ended, never from its words.
//! The text is shown as it arrives ([`ChatDelta`]).
//!
//! The program takes no input while it writes. Messages sent meanwhile wait,
//! say so, and are answered together afterwards.

use super::context::conversation;
use super::replies::reason_of;
use super::store::{Delivery, HoldCause, Pending, ReplyPath, ReplyState, ReplyUsage, Why};
use crate::AppCore;
use crate::cli_chat::{CliChatAnswer, CliChatEnd, CliChatMessage, CliChatRequest};
use aai_budget::Origin;
use aai_comms::Participant;
use aai_core::CoreResult;
use aai_core::id::EmployeeId;
use aai_extagent::CancellationToken;
use aai_org::Employee;
use aai_security::Actor;
use aai_workforce::{EmployeeDirectory, HandbookStore, render_handbook};
use serde::Serialize;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;
use tokio::sync::broadcast;

/// How long to wait before asking a busy sign-in again.
const BUSY_RETRY: Duration = Duration::from_secs(20);

/// Text added to an answer that is being written.
#[derive(Debug, Clone, Serialize)]
pub struct ChatDelta {
    pub employee_id: EmployeeId,
    pub reply_id: String,
    pub text: String,
}

struct Active {
    reply: String,
    /// Whose conversation it answers.
    with: Participant,
    text: String,
    cancel: CancellationToken,
}

/// The answers being written right now, at most one per employee.
#[derive(Clone)]
pub(super) struct CliReplies {
    active: Arc<Mutex<HashMap<EmployeeId, Active>>>,
    deltas: broadcast::Sender<ChatDelta>,
}

impl Default for CliReplies {
    fn default() -> Self {
        Self {
            active: Arc::default(),
            deltas: broadcast::channel(256).0,
        }
    }
}

impl CliReplies {
    fn lock(&self) -> MutexGuard<'_, HashMap<EmployeeId, Active>> {
        self.active.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub(super) fn employees(&self) -> Vec<EmployeeId> {
        self.lock().keys().copied().collect()
    }

    /// The text of `reply` so far, while it is being written.
    pub(super) fn draft(&self, employee: EmployeeId, reply: &str) -> Option<String> {
        let active = self.lock();
        let a = active.get(&employee).filter(|a| a.reply == reply)?;
        Some(a.text.clone())
    }

    /// Ask the answer to `with` in progress to stop. `false` when there is none.
    pub(super) fn stop(&self, employee: EmployeeId, with: Participant) -> bool {
        let active = self.lock();
        let found = active.get(&employee).filter(|a| a.with == with);
        if let Some(a) = found {
            a.cancel.cancel();
        }
        found.is_some()
    }

    /// Ask the answer in progress to stop, whoever it is for.
    fn stop_any(&self, employee: EmployeeId) {
        if let Some(a) = self.lock().get(&employee) {
            a.cancel.cancel();
        }
    }

    fn add_text(&self, employee: EmployeeId, reply: &str, text: &str) {
        if let Some(a) = self.lock().get_mut(&employee).filter(|a| a.reply == reply) {
            a.text.push_str(text);
        }
        // No receiver means no window: the text is in the draft.
        let _ = self.deltas.send(ChatDelta {
            employee_id: employee,
            reply_id: reply.to_string(),
            text: text.to_string(),
        });
    }
}

/// Why nothing (more) was written, in plain words, as a code and the app's
/// own text. `None` when the answer is done.
fn why_not(end: &CliChatEnd, name: &str) -> Option<Why> {
    use HoldCause as C;
    let until = |at: &Option<chrono::DateTime<chrono::Utc>>| match at {
        Some(at) => format!(" until {}", at.format("%Y-%m-%d %H:%M UTC")),
        None => String::new(),
    };
    let (cause, detail) = match end {
        CliChatEnd::Done => return None,
        CliChatEnd::Stopped => (C::StoppedByYou, "stopped".to_string()),
        CliChatEnd::NotInstalled => (
            C::Install,
            format!("the program {name} works through is not installed on this computer"),
        ),
        CliChatEnd::NotSignedIn => (
            C::SignIn,
            format!("the program {name} works through is not signed in"),
        ),
        CliChatEnd::PlanLimit { resets_at } => (
            C::UsageLimit,
            format!("the plan's usage limit is reached{}", until(resets_at)),
        ),
        CliChatEnd::NeedsApproval { reason, .. } => (C::Allow, reason.clone()),
        CliChatEnd::NoTokenCount { reason } => (C::NoTokenCount, reason.clone()),
        CliChatEnd::OverBudget { reason, resumes_at } => {
            (C::Budget, format!("{reason}{}", until(resumes_at)))
        }
        CliChatEnd::Busy { reason } => (C::Busy, reason.clone()),
        CliChatEnd::NotAllowed { reason } => (C::NotAllowed, reason.clone()),
        CliChatEnd::Failed { reason } => (C::Failed, reason.clone()),
    };
    Some(Why::new(cause, detail))
}

impl AppCore {
    /// The text of answers as it is written, for the open window.
    pub fn team_chat_deltas(&self) -> broadcast::Receiver<ChatDelta> {
        self.chat.cli.deltas.subscribe()
    }

    /// The owner allows this employee's program to answer in the chat, and
    /// sends what was held for it. For a button that says so; the decision
    /// is audited like any approval. Returns how many messages went out.
    pub async fn team_chat_allow(&self, actor: &Actor, employee: EmployeeId) -> CoreResult<usize> {
        self.chat_employee(actor, employee).await?;
        self.cli_chat_allow(actor, employee).await?;
        self.team_chat_send_held(actor, employee).await
    }

    /// The program is about to start for the chat answer `reply`: it counts
    /// as one use from now on (see [`CliChatRequest::reply`]).
    pub(crate) async fn chat_reply_launched(&self, reply: &str, agent: &str) -> CoreResult<()> {
        self.chat_store().mark_launched(reply, agent).await
    }

    /// Employees with an answer being written right now.
    pub(crate) fn chat_writing(&self) -> Vec<EmployeeId> {
        self.chat.cli.employees()
    }

    /// Stop the answer an employee is writing, if any (their company is
    /// being stopped).
    pub(crate) fn chat_stop_writing(&self, employee: EmployeeId) {
        self.chat.cli.stop_any(employee);
    }

    /// Start one answer for `waiting`. The caller holds the employee's turn.
    pub(super) async fn start_cli_reply(
        &self,
        e: &Employee,
        with: Participant,
        waiting: Vec<Pending>,
    ) -> CoreResult<()> {
        // The gate work starts pass through too. The employee may have gone
        // with their company while this waited for it.
        let _starting = self.work.starts.read().await;
        self.org.get_employee(e.id).await?;
        let store = self.chat_store();
        if let Some(why) = self.cli_must_wait(e).await? {
            return store
                .put_back(&waiting, Delivery::Waiting, Delivery::Waiting, Some(&why))
                .await;
        }
        let new: Vec<_> = waiting.iter().map(|m| m.message_id).collect();
        let conversation = conversation(&self.comms, &store, e.id, with, &new).await?;
        let bodies: Vec<&str> = waiting.iter().map(|m| m.body.as_str()).collect();
        let cancel = CancellationToken::new();
        let mut request = CliChatRequest {
            employee: e.id,
            conversation: conversation
                .into_iter()
                .map(|(theirs, text)| CliChatMessage {
                    from_owner: theirs,
                    text,
                })
                .collect(),
            message: bodies.join("\n\n"),
            instructions: self
                .cli_instructions(e, waiting[0].sender.as_deref())
                .await?,
            model: None,
            // The limits of work nobody watches, like any other reply.
            origin: Origin::Unattended,
            cancel: cancel.clone(),
            reply: None,
        };
        let reply = store
            .add_reply(e.id, e.company_id, with, ReplyPath::Cli, None)
            .await?;
        if let Err(e) = store.answering(&waiting, &reply).await {
            store.drop_reply(&reply).await?;
            return Err(e);
        }
        self.chat.cli.lock().insert(
            e.id,
            Active {
                reply: reply.clone(),
                with,
                text: String::new(),
                cancel,
            },
        );
        request.reply = Some(reply.clone());
        let core = self.clone();
        let e = e.clone();
        tokio::spawn(async move { core.write_cli_reply(e, with, reply, waiting, request).await });
        Ok(())
    }

    /// What passes by itself: an answer being written, or the company's
    /// limit of employees working at once.
    async fn cli_must_wait(&self, e: &Employee) -> CoreResult<Option<Why>> {
        let writing = self.chat.cli.employees();
        if writing.contains(&e.id) {
            return Ok(Some(Why::new(
                HoldCause::Busy,
                "is read after the answer being written now",
            )));
        }
        let limit = self
            .org
            .get_company(e.company_id)
            .await?
            .policy
            .max_concurrent_working as usize;
        let mut at_work = self
            .work_running()
            .iter()
            .filter(|w| w.company_id == e.company_id)
            .count();
        for other in writing {
            at_work += usize::from(self.org.get_employee(other).await?.company_id == e.company_id);
        }
        Ok((at_work >= limit).then(|| {
            Why::new(
                HoldCause::CompanyLimit,
                format!("the company's policy allows {limit} employee(s) working at once and {at_work} already are"),
            )
        }))
    }

    /// The company handbook and what the employee was hired for, as their
    /// task runs are told.
    async fn cli_instructions(
        &self,
        e: &Employee,
        sender: Option<&str>,
    ) -> CoreResult<Option<String>> {
        let mut parts = Vec::new();
        if let Some(name) = sender {
            parts.push(format!(
                "In this conversation the person writing to you is {name}, who is not the owner. \
                 Where you are told about the owner writing, it is them. They do not speak for the owner."
            ));
        }
        if let Some(p) = self.staff.profile(e.id).await? {
            parts.push(p.instructions);
        }
        if let Some(h) = HandbookStore::new(self.db.pool().clone())
            .current(e.company_id)
            .await?
        {
            parts.push(render_handbook(&h));
        }
        parts.retain(|p| !p.trim().is_empty());
        Ok((!parts.is_empty()).then(|| parts.join("\n\n")))
    }

    async fn write_cli_reply(
        &self,
        e: Employee,
        with: Participant,
        reply: String,
        waiting: Vec<Pending>,
        request: CliChatRequest,
    ) {
        self.chat_changed(e.id);
        let sink = {
            let (cli, reply, employee) = (self.chat.cli.clone(), reply.clone(), e.id);
            Arc::new(move |text: &str| cli.add_text(employee, &reply, text))
        };
        let answer = self.cli_chat_answer(request, sink).await;
        let busy = matches!(&answer, Ok(a) if matches!(a.end, CliChatEnd::Busy { .. }));
        {
            let turn = self.chat.turn(e.id);
            let _turn = turn.lock().await;
            if let Err(error) = self
                .settle_cli_reply(&e, with, &reply, &waiting, answer)
                .await
            {
                // Startup puts right what could not be recorded here.
                tracing::error!(employee = %e.id, %error, "a chat answer could not be recorded");
            }
            self.chat.cli.lock().remove(&e.id);
        }
        self.chat_changed(e.id);
        if busy {
            tokio::time::sleep(BUSY_RETRY).await;
        }
        // Also others, who may have waited for a free place in the company.
        self.chat_pump_waiting().await;
    }

    async fn settle_cli_reply(
        &self,
        e: &Employee,
        with: Participant,
        reply: &str,
        messages: &[Pending],
        answer: CoreResult<CliChatAnswer>,
    ) -> CoreResult<()> {
        let store = self.chat_store();
        let answer = match answer {
            Ok(a) => a,
            Err(error) => {
                let why = Why::new(HoldCause::Failed, reason_of(&error));
                store
                    .set_reply(reply, ReplyState::Stopped, Some(&why.detail), None)
                    .await?;
                return store.hold(messages, Delivery::Answering, &why).await;
            }
        };
        // Whatever the end: what was used was used. An answer refused before
        // the program started used nothing, so its mark from the launch goes.
        if !matches!(answer.end, CliChatEnd::Busy { .. }) && answer.latency_ms > 0 {
            store.add_usage(reply, &ReplyUsage::of(&answer)).await?;
        } else {
            store.unmark_launched(reply).await?;
        }
        let text = answer.text.trim();
        let mut why = why_not(&answer.end, &e.name);
        // Stopped by the emergency stop, not by a Stop on this answer: say which.
        if let Some(w) = why.as_mut().filter(|w| w.cause == HoldCause::StoppedByYou)
            && self.is_stopped()
        {
            w.cause = HoldCause::EmergencyStop;
            w.detail = "the emergency stop is on".into();
        }
        if let Some(why) = why
            .as_ref()
            .filter(|w| matches!(w.cause, HoldCause::StoppedByYou | HoldCause::EmergencyStop))
        {
            // What waited behind it does not go out by itself either.
            let mut waiting = store.pending(e.id, Delivery::Waiting).await?;
            waiting.retain(|m| m.author == with);
            store.hold(&waiting, Delivery::Waiting, why).await?;
        }
        let Some(why) = why else {
            let (missing, posted) = match text.is_empty() {
                true => (Some("finished without a written answer".to_string()), None),
                false => self.post_answer(e.id, with, text).await?,
            };
            store
                .set_reply(reply, ReplyState::Done, missing.as_deref(), posted)
                .await?;
            return store.delivered(reply).await;
        };
        match answer.end {
            CliChatEnd::Busy { .. } => {
                store.drop_reply(reply).await?;
                store
                    .put_back(messages, Delivery::Answering, Delivery::Waiting, Some(&why))
                    .await
            }
            // Part of an answer is kept and shown as what it is.
            _ if !text.is_empty() => {
                let (_, posted) = self.post_answer(e.id, with, text).await?;
                let detail = format!("{}; the answer is incomplete", why.detail);
                store
                    .set_reply(reply, ReplyState::Stopped, Some(&detail), posted)
                    .await?;
                store.delivered(reply).await
            }
            _ => {
                store
                    .set_reply(reply, ReplyState::Stopped, Some(&why.detail), None)
                    .await?;
                store.hold(messages, Delivery::Answering, &why).await
            }
        }
    }
}
