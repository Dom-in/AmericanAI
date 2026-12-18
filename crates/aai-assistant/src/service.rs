//! [`Assistant`]: owner turns, delegation, proposals and the pause switch.

use crate::action::{self, CompanyRef, Decision, Delegate, Interpretation, clip, owner_only};
use crate::model::*;
use crate::planning::PlanningDesk;
use crate::prompt;
use crate::store::{NewMessage, Store};
use aai_core::id::{CompanyId, TaskId};
use aai_core::{CoreError, CoreResult, EventBus};
use aai_gateway::{CallContext, ChatRequest, ContentPart, Message, Role as ChatRole};
use aai_org::{Employee, EmploymentStatus, OrgService};
use aai_router::{Router, RoutingRequest};
use aai_storage::Db;
use aai_tasks::{Actor, NewTask, Origin, TaskCategory, TaskService, TaskStatus};
use chrono::{DateTime, Duration as TimeDelta, SubsecRound, Utc};
use std::cmp::Reverse;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{Mutex, broadcast};

/// A source of the current time, injectable for tests.
pub type Clock = Arc<dyn Fn() -> DateTime<Utc> + Send + Sync>;

/// Settings key of the "pause automatic delegation" switch.
pub const PAUSED_SETTING: &str = "assistant.automatic_paused";

/// The longest owner message the assistant reads.
pub const MAX_OWNER_TEXT: usize = 8_000;

/// Limits and timings. The defaults suit one owner at a desk.
#[derive(Debug, Clone)]
pub struct AssistantConfig {
    /// Owner messages per minute (all conversations) before turns are refused.
    pub max_owner_messages_per_minute: u32,
    /// Delegations per rolling hour before further ones are only proposed.
    pub max_delegations_per_hour: u32,
    /// Most delegations one confirmed split may carry.
    pub max_split: usize,
    /// Earlier messages shown to the model, as fenced data.
    pub history_messages: i64,
    /// How often the follower re-checks every open delegation.
    pub follow_interval: Duration,
    /// How long a planning request may go without a session before the
    /// follower looks for it, and gives up if there is none.
    pub planning_start_grace: Duration,
    /// Output tokens allowed for the model's decision.
    pub max_tokens: u32,
}

impl Default for AssistantConfig {
    fn default() -> Self {
        Self {
            max_owner_messages_per_minute: 12,
            max_delegations_per_hour: 20,
            max_split: 5,
            history_messages: 8,
            follow_interval: Duration::from_secs(30),
            planning_start_grace: Duration::from_secs(30 * 60),
            max_tokens: 1_024,
        }
    }
}

/// The owner's main assistant. Cheap to clone; clones share state.
#[derive(Clone)]
pub struct Assistant {
    pub(crate) inner: Arc<Inner>,
}

pub(crate) struct Inner {
    pub db: Db,
    pub store: Store,
    pub tasks: TaskService,
    pub org: OrgService,
    pub router: Router,
    pub planning: Option<Arc<dyn PlanningDesk>>,
    pub bus: EventBus,
    pub config: AssistantConfig,
    pub clock: Clock,
    pub events: broadcast::Sender<AssistantMessage>,
    /// One owner turn at a time.
    pub turn_lock: Mutex<()>,
    /// One follow-up pass at a time.
    pub follow_lock: Mutex<()>,
}

/// Builds an [`Assistant`].
pub struct AssistantBuilder {
    db: Db,
    bus: EventBus,
    router: Router,
    tasks: TaskService,
    org: OrgService,
    planning: Option<Arc<dyn PlanningDesk>>,
    config: AssistantConfig,
    clock: Clock,
}

impl AssistantBuilder {
    /// Enable `start_planning`. Without a desk, planning requests are answered
    /// with a note that planning is unavailable.
    pub fn planning(mut self, desk: Arc<dyn PlanningDesk>) -> Self {
        self.planning = Some(desk);
        self
    }

    pub fn config(mut self, config: AssistantConfig) -> Self {
        self.config = config;
        self
    }

    pub fn clock(mut self, clock: Clock) -> Self {
        self.clock = clock;
        self
    }

    pub fn build(self) -> Assistant {
        let (events, _) = broadcast::channel(256);
        Assistant {
            inner: Arc::new(Inner {
                store: Store::new(self.db.pool().clone()),
                db: self.db,
                tasks: self.tasks,
                org: self.org,
                router: self.router,
                planning: self.planning,
                bus: self.bus,
                config: self.config,
                clock: self.clock,
                events,
                turn_lock: Mutex::new(()),
                follow_lock: Mutex::new(()),
            }),
        }
    }
}

/// What the model decided, and which model decided it.
struct ModelVerdict {
    decisions: Vec<Decision>,
    model_id: String,
}

impl Assistant {
    /// Start building an assistant over the app's shared services. `bus` is
    /// the bus the task engine publishes on (the follower listens to it).
    pub fn builder(
        db: Db,
        bus: EventBus,
        router: Router,
        tasks: TaskService,
        org: OrgService,
    ) -> AssistantBuilder {
        AssistantBuilder {
            db,
            bus,
            router,
            tasks,
            org,
            planning: None,
            config: AssistantConfig::default(),
            clock: Arc::new(aai_core::now),
        }
    }

    pub(crate) fn now(&self) -> DateTime<Utc> {
        (self.inner.clock)().trunc_subsecs(6)
    }

    pub(crate) fn emit(&self, message: &AssistantMessage) {
        let _ = self.inner.events.send(message.clone());
    }

    /// Every message the assistant or the owner writes, as it is written
    /// (owner messages, confirmations, follow-up reports...). For the UI.
    pub fn subscribe(&self) -> broadcast::Receiver<AssistantMessage> {
        self.inner.events.subscribe()
    }

    // --- conversations -------------------------------------------------

    /// The main conversation: the oldest one, created on first use.
    pub async fn main_conversation(&self) -> CoreResult<Conversation> {
        let _turn = self.inner.turn_lock.lock().await;
        match self.inner.store.conversations().await?.into_iter().next() {
            Some(c) => Ok(c),
            None => {
                self.inner
                    .store
                    .create_conversation("Assistant", self.now())
                    .await
            }
        }
    }

    pub async fn create_conversation(&self, title: &str) -> CoreResult<Conversation> {
        let title = title.trim();
        let title = if title.is_empty() { "Assistant" } else { title };
        self.inner
            .store
            .create_conversation(&clip(title, 120), self.now())
            .await
    }

    pub async fn conversations(&self) -> CoreResult<Vec<Conversation>> {
        self.inner.store.conversations().await
    }

    /// The last `limit` messages of a conversation, oldest first.
    pub async fn messages(
        &self,
        conversation: ConversationId,
        limit: u32,
    ) -> CoreResult<Vec<AssistantMessage>> {
        self.require_conversation(conversation).await?;
        self.inner
            .store
            .recent_messages(conversation, i64::from(limit.clamp(1, 1_000)))
            .await
    }

    async fn require_conversation(&self, id: ConversationId) -> CoreResult<Conversation> {
        self.inner
            .store
            .conversation(id)
            .await?
            .ok_or_else(|| CoreError::not_found("assistant conversation", id))
    }

    // --- pause switch --------------------------------------------------

    /// Whether automatic delegation is paused (delegations are only proposed).
    pub async fn paused(&self) -> CoreResult<bool> {
        Ok(self
            .inner
            .db
            .settings()
            .get::<bool>(PAUSED_SETTING)
            .await?
            .unwrap_or(false))
    }

    pub async fn set_paused(&self, paused: bool) -> CoreResult<()> {
        self.inner
            .db
            .settings()
            .set(PAUSED_SETTING, &paused)
            .await?;
        Ok(())
    }

    // --- records -------------------------------------------------------

    /// Delegations, oldest first: only those still followed, or all.
    pub async fn delegations(&self, open_only: bool) -> CoreResult<Vec<Delegation>> {
        self.inner.store.delegations(open_only).await
    }

    /// Proposals waiting for the owner, oldest first.
    pub async fn open_proposals(&self) -> CoreResult<Vec<Proposal>> {
        self.inner.store.open_proposals().await
    }

    /// Proposals oldest first: only the open ones, or all of them with their
    /// decision (`status` confirmed or dismissed, `decided_at`).
    pub async fn proposals(&self, open_only: bool) -> CoreResult<Vec<Proposal>> {
        self.inner.store.proposals(open_only).await
    }

    pub async fn proposal(&self, id: ProposalId) -> CoreResult<Proposal> {
        self.inner
            .store
            .proposal(id)
            .await?
            .ok_or_else(|| CoreError::not_found("assistant proposal", id))
    }

    // --- owner turns ---------------------------------------------------

    /// Handle one owner message: store it, let the model choose one of the
    /// allowed actions, validate that choice, carry it out (or propose it),
    /// and store the reply. At most one delegation is made per message.
    ///
    /// Errors only for an empty or over-long message, an unknown
    /// conversation, the per-minute limit, or storage failures; a model
    /// that cannot be reached is answered with a notice in the conversation.
    pub async fn send(&self, conversation: ConversationId, text: &str) -> CoreResult<TurnOutcome> {
        let text = text.trim();
        if text.is_empty() {
            return Err(CoreError::Invalid("say what you need".into()));
        }
        if text.chars().count() > MAX_OWNER_TEXT {
            return Err(CoreError::Invalid(format!(
                "that message is longer than {MAX_OWNER_TEXT} characters"
            )));
        }
        let _turn = self.inner.turn_lock.lock().await;
        self.require_conversation(conversation).await?;
        let store = &self.inner.store;
        let now = self.now();
        let recent = store
            .owner_messages_since(now - TimeDelta::seconds(60))
            .await?;
        if recent >= i64::from(self.inner.config.max_owner_messages_per_minute) {
            return Err(CoreError::Conflict(
                "you're sending messages faster than I act on them; wait a moment and try again"
                    .into(),
            ));
        }

        let history = store
            .recent_messages(conversation, self.inner.config.history_messages)
            .await?;
        let owner_message = store
            .add_message(
                conversation,
                NewMessage {
                    role: Role::Owner,
                    kind: MessageKind::Owner,
                    body: text.to_string(),
                    links: Vec::new(),
                    company_id: None,
                    delegation_id: None,
                    proposal_id: None,
                },
                now,
            )
            .await?;
        self.emit(&owner_message);

        let companies = self.companies().await?;
        let paused = self.paused().await?;
        let verdict = match self.ask_model(&companies, &history, text, paused).await {
            Ok(v) => v,
            Err(notice) => {
                let reply = self
                    .post(
                        conversation,
                        NewMessage::assistant(MessageKind::Notice, notice),
                    )
                    .await?;
                return Ok(TurnOutcome {
                    owner_message,
                    replies: vec![reply],
                    action: TurnAction::Failed,
                    model_id: None,
                });
            }
        };

        let (replies, action) = self
            .act(conversation, owner_message.id, verdict.decisions, paused)
            .await?;
        Ok(TurnOutcome {
            owner_message,
            replies,
            action,
            model_id: Some(verdict.model_id),
        })
    }

    /// The owner's companies with their descriptions, by name.
    pub(crate) async fn companies(&self) -> CoreResult<Vec<(CompanyRef, String)>> {
        let mut companies: Vec<(CompanyRef, String)> = self
            .inner
            .org
            .list_companies()
            .await?
            .into_iter()
            .map(|c| {
                (
                    CompanyRef {
                        id: c.id,
                        name: c.name,
                    },
                    if c.description.trim().is_empty() {
                        c.mission
                    } else {
                        c.description
                    },
                )
            })
            .collect();
        companies.sort_by_key(|c| c.0.name.to_lowercase());
        Ok(companies)
    }

    /// Ask the model which action to take. Retries once when the model
    /// answered in plain text or with malformed arguments. `Err` is the
    /// notice to show the owner.
    async fn ask_model(
        &self,
        companies: &[(CompanyRef, String)],
        history: &[AssistantMessage],
        text: &str,
        paused: bool,
    ) -> Result<ModelVerdict, String> {
        let refs: Vec<CompanyRef> = companies.iter().map(|(c, _)| c.clone()).collect();
        let mut messages = vec![Message::user(text)];
        let give_up = "I couldn't work out what to do with that, so I haven't sent anything. \
                       Could you say it another way, and name the company if it's for one?"
            .to_string();
        for _attempt in 0..2 {
            let chat = ChatRequest {
                model: String::new(),
                system: Some(prompt::system_prompt(companies, history, paused)),
                messages: messages.clone(),
                tools: action::tool_specs(),
                max_tokens: Some(self.inner.config.max_tokens),
                temperature: Some(0.0),
                json_schema: None,
            };
            let request = RoutingRequest::new(chat, "assistant").with_context(CallContext {
                employee_id: None,
                task_id: None,
                purpose: Some("assistant".into()),
            });
            let routed = self.inner.router.chat(&request).await.map_err(|e| {
                tracing::warn!(error = %e, "assistant: no model answered");
                format!(
                    "I couldn't reach a model to read that, so nothing was sent anywhere. ({e})"
                )
            })?;
            let calls: Vec<(String, String, serde_json::Value)> = routed
                .response
                .tool_calls()
                .map(|(id, name, args)| (id.to_string(), name.to_string(), args.clone()))
                .collect();
            messages.push(routed.response.message.clone());
            if calls.is_empty() {
                messages.push(Message::user(prompt::CALL_A_TOOL));
                continue;
            }
            let mut decisions = Vec::new();
            let mut feedback = Vec::new();
            for (id, name, args) in &calls {
                match action::interpret(name, args, &refs, text) {
                    Interpretation::Decided(d) => {
                        decisions.push(d);
                        feedback.push((id.clone(), None));
                    }
                    Interpretation::Malformed(why) => feedback.push((id.clone(), Some(why))),
                }
            }
            if feedback.iter().all(|(_, problem)| problem.is_none()) || !decisions.is_empty() {
                return Ok(ModelVerdict {
                    decisions,
                    model_id: routed.model_id,
                });
            }
            messages.push(Message {
                role: ChatRole::Tool,
                content: feedback
                    .into_iter()
                    .map(|(call_id, problem)| ContentPart::ToolResult {
                        call_id,
                        content: problem.unwrap_or_else(|| "Not carried out.".into()),
                        is_error: true,
                    })
                    .collect(),
            });
        }
        Err(give_up)
    }

    /// Carry out the decisions of one turn: refusals win, several
    /// delegations become a proposal, one delegation is made (or proposed
    /// while paused or over the hourly limit), otherwise the first answer or
    /// question is given.
    async fn act(
        &self,
        conversation: ConversationId,
        request: AssistantMessageId,
        decisions: Vec<Decision>,
        paused: bool,
    ) -> CoreResult<(Vec<AssistantMessage>, TurnAction)> {
        if let Some(refusal) = decisions.iter().find_map(|d| match d {
            Decision::Refuse(r) => Some(r.clone()),
            _ => None,
        }) {
            tracing::info!(reason = ?refusal.reason, "assistant refused a model action");
            let m = self
                .post(
                    conversation,
                    NewMessage::assistant(MessageKind::Refusal, refusal.message),
                )
                .await?;
            return Ok((vec![m], TurnAction::Refused));
        }
        let mut delegates: Vec<Delegate> = decisions
            .iter()
            .filter_map(|d| match d {
                Decision::Delegate(d) => Some(d.clone()),
                _ => None,
            })
            .collect();
        if delegates.len() > 1 {
            delegates.truncate(self.inner.config.max_split);
            return self
                .propose(conversation, request, delegates, ProposalReason::Split)
                .await;
        }
        if let Some(d) = delegates.pop() {
            if paused {
                return self
                    .propose(conversation, request, vec![d], ProposalReason::Paused)
                    .await;
            }
            let hour_ago = self.now() - TimeDelta::hours(1);
            let sent = self.inner.store.delegations_since(hour_ago).await?;
            if sent >= i64::from(self.inner.config.max_delegations_per_hour) {
                return self
                    .propose(conversation, request, vec![d], ProposalReason::RateLimit)
                    .await;
            }
            return self.delegate(conversation, Some(request), &d).await;
        }
        match decisions.into_iter().next() {
            Some(Decision::Answer(query)) => {
                let (body, links) = self.answer(query).await?;
                let m = self
                    .post(
                        conversation,
                        NewMessage::assistant(MessageKind::Answer, body).links(links),
                    )
                    .await?;
                Ok((vec![m], TurnAction::Answered { query }))
            }
            Some(Decision::Clarify(question)) => {
                let m = self
                    .post(
                        conversation,
                        NewMessage::assistant(MessageKind::Clarify, question),
                    )
                    .await?;
                Ok((vec![m], TurnAction::Clarified))
            }
            _ => {
                let m = self
                    .post(
                        conversation,
                        NewMessage::assistant(
                            MessageKind::Notice,
                            "I couldn't work out what to do with that, so I haven't sent anything.",
                        ),
                    )
                    .await?;
                Ok((vec![m], TurnAction::Failed))
            }
        }
    }

    pub(crate) async fn post(
        &self,
        conversation: ConversationId,
        message: NewMessage,
    ) -> CoreResult<AssistantMessage> {
        let m = self
            .inner
            .store
            .add_message(conversation, message, self.now())
            .await?;
        self.emit(&m);
        Ok(m)
    }

    // --- proposals -----------------------------------------------------

    async fn propose(
        &self,
        conversation: ConversationId,
        request: AssistantMessageId,
        actions: Vec<Delegate>,
        reason: ProposalReason,
    ) -> CoreResult<(Vec<AssistantMessage>, TurnAction)> {
        let now = self.now();
        let proposal = Proposal {
            id: ProposalId::new(),
            conversation_id: conversation,
            request_message_id: Some(request),
            actions,
            reason,
            status: ProposalStatus::Open,
            created_at: now,
            decided_at: None,
        };
        let list = proposal.actions.iter().map(describe).collect::<Vec<_>>();
        let body = match reason {
            ProposalReason::Paused => format!(
                "Automatic sending is paused, so I haven't sent this. I'd {}. Confirm to send it.",
                list.join("; ")
            ),
            ProposalReason::Split => format!(
                "This would go to {} places, so I'd like your OK first:\n{}\nConfirm to send all of them, or dismiss.",
                list.len(),
                list.iter()
                    .enumerate()
                    .map(|(i, l)| format!("{}. {l}", i + 1))
                    .collect::<Vec<_>>()
                    .join("\n")
            ),
            ProposalReason::RateLimit => format!(
                "I've already sent {} requests in the last hour, so I'm holding this one until you confirm. I'd {}.",
                self.inner.config.max_delegations_per_hour,
                list.join("; ")
            ),
        };
        let mut message = NewMessage::assistant(MessageKind::Proposal, body)
            .proposal(proposal.id)
            .links(vec![Link::new(
                LinkKind::Proposal,
                proposal.id,
                "Proposed delegation",
            )]);
        if let [only] = proposal.actions.as_slice() {
            message = message.company(only.company);
        }
        let m = self.inner.store.insert_proposal(&proposal, message).await?;
        self.emit(&m);
        Ok((
            vec![m],
            TurnAction::Proposed {
                proposal: proposal.id,
                reason,
            },
        ))
    }

    /// The owner confirmed a proposal: carry out each of its delegations.
    /// Company existence and the owner-only rule are checked again; the
    /// pause switch and the hourly limit do not apply to what the owner
    /// confirmed explicitly.
    pub async fn confirm_proposal(&self, id: ProposalId) -> CoreResult<Vec<AssistantMessage>> {
        let _turn = self.inner.turn_lock.lock().await;
        let proposal = self
            .inner
            .store
            .proposal(id)
            .await?
            .ok_or_else(|| CoreError::not_found("assistant proposal", id))?;
        if !self
            .inner
            .store
            .decide_proposal(id, ProposalStatus::Confirmed, self.now())
            .await?
        {
            return Err(CoreError::Conflict(format!(
                "this proposal was already {}",
                proposal.status
            )));
        }
        let mut replies = Vec::new();
        for d in proposal.actions.iter().take(self.inner.config.max_split) {
            if owner_only(&format!("{}\n{}", d.title, d.detail)) {
                replies.push(
                    self.post(
                        proposal.conversation_id,
                        NewMessage::assistant(MessageKind::Refusal, action::OWNER_ONLY_MESSAGE),
                    )
                    .await?,
                );
                continue;
            }
            let (mut out, _) = self
                .delegate(proposal.conversation_id, proposal.request_message_id, d)
                .await?;
            replies.append(&mut out);
        }
        Ok(replies)
    }

    pub async fn dismiss_proposal(&self, id: ProposalId) -> CoreResult<()> {
        let proposal = self
            .inner
            .store
            .proposal(id)
            .await?
            .ok_or_else(|| CoreError::not_found("assistant proposal", id))?;
        if !self
            .inner
            .store
            .decide_proposal(id, ProposalStatus::Dismissed, self.now())
            .await?
        {
            return Err(CoreError::Conflict(format!(
                "this proposal was already {}",
                proposal.status
            )));
        }
        Ok(())
    }

    // --- delegation ----------------------------------------------------

    /// The employee who takes delegated work: the CEO, else the most senior
    /// employee (first hired among equals). Suspended people are skipped.
    pub(crate) async fn lead_of(&self, company: CompanyId) -> CoreResult<Option<Employee>> {
        Ok(self
            .inner
            .org
            .list_employees(company, false)
            .await?
            .into_iter()
            .filter(|e| e.status != EmploymentStatus::Suspended)
            .min_by_key(|e| Reverse(e.role_kind.rank())))
    }

    /// The task engine acting for this conversation: attributed to the
    /// system, with origin `assistant:<conversation>`.
    fn tasks_for(&self, conversation: ConversationId) -> TaskService {
        let origin =
            Origin::new(format!("assistant:{conversation}")).expect("a uuid is a valid origin id");
        self.inner.tasks.acting_with_origin(Actor::System, origin)
    }

    /// Make one delegation and confirm it. A failure to create the record
    /// (company gone, planning unavailable) is reported in the conversation
    /// rather than returned.
    async fn delegate(
        &self,
        conversation: ConversationId,
        request: Option<AssistantMessageId>,
        d: &Delegate,
    ) -> CoreResult<(Vec<AssistantMessage>, TurnAction)> {
        match self.try_delegate(conversation, request, d).await {
            Ok((m, delegation)) => Ok((vec![m], TurnAction::Delegated { delegation })),
            Err(e) => {
                tracing::warn!(error = %e, company = %d.company, "assistant could not delegate");
                let body = match &e {
                    CoreError::NotFound { entity, .. } if *entity == "company" => {
                        format!("I couldn't send that: {} no longer exists.", d.company_name)
                    }
                    other => format!("I couldn't send that to {}: {other}", d.company_name),
                };
                let m = self
                    .post(
                        conversation,
                        NewMessage::assistant(MessageKind::Notice, body),
                    )
                    .await?;
                Ok((vec![m], TurnAction::Failed))
            }
        }
    }

    async fn try_delegate(
        &self,
        conversation: ConversationId,
        request: Option<AssistantMessageId>,
        d: &Delegate,
    ) -> CoreResult<(AssistantMessage, DelegationId)> {
        let company = self.inner.org.get_company(d.company).await?;
        let id = DelegationId::new();
        let now = self.now();
        let mut delegation = Delegation {
            id,
            conversation_id: conversation,
            request_message_id: request,
            kind: d.kind,
            company_id: company.id,
            title: d.title.clone(),
            detail: d.detail.clone(),
            task_id: None,
            plan_session_id: None,
            last_reported: None,
            outcome: None,
            created_at: now,
            updated_at: now,
            closed_at: None,
        };
        let company_link = Link::new(LinkKind::Company, company.id, company.name.clone());
        match d.kind {
            DelegationKind::Task | DelegationKind::Question => {
                let lead = self.lead_of(company.id).await?;
                let task = self
                    .tasks_for(conversation)
                    .create_task(task_for(d, lead.as_ref()))
                    .await?;
                delegation.task_id = Some(task.id);
                let who = match &lead {
                    Some(e) => format!("{} ({}) has it.", e.name, e.title),
                    None => format!(
                        "Nobody leads {} yet, so it waits on their board as ready work.",
                        company.name
                    ),
                };
                let body = match d.kind {
                    DelegationKind::Question => format!(
                        "Asked {}: \u{201c}{}\u{201d} {who} I'll tell you when the answer comes.",
                        company.name,
                        clip(&d.title, 200)
                    ),
                    _ => format!(
                        "Sent to {}: \u{201c}{}\u{201d}. {who} I'll tell you when it's done.",
                        company.name, d.title
                    ),
                };
                let links = vec![task_link(task.id, &task.title), company_link];
                let m = self
                    .inner
                    .store
                    .insert_delegation(&delegation, confirmation(body, links, &delegation))
                    .await?;
                self.emit(&m);
                Ok((m, id))
            }
            DelegationKind::Planning => {
                let desk = self.inner.planning.clone().ok_or_else(|| {
                    CoreError::Invalid(
                        "planning isn't set up, so I can't start a plan; I can send it as a task instead".into(),
                    )
                })?;
                let body = format!(
                    "Asked {} to plan: \u{201c}{}\u{201d}. Their CEO is drafting a plan; I'll tell you when it's ready for your approval.",
                    company.name,
                    clip(&d.title, 200)
                );
                let m = self
                    .inner
                    .store
                    .insert_delegation(
                        &delegation,
                        confirmation(body, vec![company_link], &delegation),
                    )
                    .await?;
                self.emit(&m);
                let this = self.clone();
                let objective = d.title.clone();
                tokio::spawn(async move {
                    this.start_planning(desk, delegation, objective).await;
                });
                Ok((m, id))
            }
        }
    }

    /// Start the planning session behind a delegation (in the background:
    /// drafting a plan takes as long as the model does).
    async fn start_planning(
        &self,
        desk: Arc<dyn PlanningDesk>,
        delegation: Delegation,
        objective: String,
    ) {
        match desk.start(delegation.company_id, &objective).await {
            Ok(session) => {
                if let Err(e) = self
                    .inner
                    .store
                    .set_plan_session(delegation.id, session, self.now())
                    .await
                {
                    tracing::error!(error = %e, "assistant: could not record the planning session");
                    return;
                }
                if let Err(e) = self.follow_delegation(delegation.id).await {
                    tracing::warn!(error = %e, "assistant: follow-up after planning start failed");
                }
            }
            Err(e) => {
                tracing::warn!(error = %e, "assistant: planning did not start");
                if let Err(e) = self.report_planning_not_started(&delegation, &e).await {
                    tracing::error!(error = %e, "assistant: could not report the planning failure");
                }
            }
        }
    }
}

/// "send a task to Acme: “Build it”".
pub(crate) fn describe(d: &Delegate) -> String {
    match d.kind {
        DelegationKind::Task => format!(
            "send {} the task \u{201c}{}\u{201d}",
            d.company_name,
            clip(&d.title, 120)
        ),
        DelegationKind::Question => format!(
            "ask {}: \u{201c}{}\u{201d}",
            d.company_name,
            clip(&d.title, 120)
        ),
        DelegationKind::Planning => format!(
            "ask {} to plan \u{201c}{}\u{201d}",
            d.company_name,
            clip(&d.title, 120)
        ),
    }
}

fn confirmation(body: String, links: Vec<Link>, d: &Delegation) -> NewMessage {
    NewMessage::assistant(MessageKind::Confirmation, body)
        .links(links)
        .company(d.company_id)
        .delegation(d.id)
}

pub(crate) fn task_link(id: TaskId, title: &str) -> Link {
    Link::new(LinkKind::Task, id, clip(title, 120))
}

/// The task a delegation becomes, for the company's lead.
fn task_for(d: &Delegate, lead: Option<&Employee>) -> NewTask {
    let footer = "Requested by the owner through the main assistant.";
    let mut new = match d.kind {
        DelegationKind::Question => {
            let mut t = NewTask::new(
                d.company,
                format!("Question from the owner: {}", clip(&d.title, 150)),
            );
            t.description = format!(
                "The owner asks:\n\n{}\n\nWrite the answer in the completion report's summary; the assistant passes it on to the owner.\n\n{footer}",
                d.title
            );
            t.category = TaskCategory::Research;
            t.spec.kind = Some("owner_question".into());
            t
        }
        _ => {
            let mut t = NewTask::new(d.company, d.title.clone());
            t.description = if d.detail.is_empty() {
                footer.to_string()
            } else {
                format!("{}\n\n{footer}", d.detail)
            };
            t.spec.acceptance_criteria = d.acceptance_criteria.clone();
            t
        }
    };
    new.status = Some(TaskStatus::Ready);
    new.assignee = lead.map(|e| e.id);
    new
}
