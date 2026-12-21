//! Owner turns: read the message, ask the model, act on its decision.

use super::{Assistant, MAX_OWNER_TEXT};
use crate::action::{self, CompanyRef, Decision, Delegate, Interpretation};
use crate::model::*;
use crate::prompt;
use crate::routing::{self, RouteHint, RouteInput};
use crate::store::NewMessage;
use aai_core::{CoreError, CoreResult};
use aai_gateway::{CallContext, ChatRequest, ContentPart, Message, Role as ChatRole};
use aai_router::RoutingRequest;
use chrono::Duration as TimeDelta;

/// What the model decided, and which model decided it.
struct ModelVerdict {
    decisions: Vec<Decision>,
    /// What each call said about routing, aligned with `decisions`.
    hints: Vec<RouteHint>,
    model_id: String,
}

impl Assistant {
    // --- owner turns ---------------------------------------------------

    /// Handle one owner message: store it, let the model choose one of the
    /// allowed actions, validate that choice, carry it out (or propose it),
    /// and store the reply. At most one delegation is made per message.
    ///
    /// Errors only for an empty or over-long message, an unknown
    /// conversation, the per-minute limit, or storage failures; a model
    /// that cannot be reached is answered with a notice in the conversation.
    pub async fn send(&self, conversation: ConversationId, text: &str) -> CoreResult<TurnOutcome> {
        self.send_by(conversation, text, None).await
    }

    /// [`Self::send`], saying who clicked ([`CallContext::by_owner`]): only
    /// the owner's own message may be answered on their personal plan.
    pub async fn send_by(
        &self,
        conversation: ConversationId,
        text: &str,
        by_owner: Option<bool>,
    ) -> CoreResult<TurnOutcome> {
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
        // Writing again answers whatever the assistant last asked here.
        store
            .answer_clarifications(conversation, owner_message.id, now)
            .await?;

        let companies = self.companies().await?;
        let paused = self.paused().await?;
        let verdict = match self
            .ask_model(&companies, &history, text, paused, by_owner)
            .await
        {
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
            .act(
                conversation,
                owner_message.id,
                verdict.decisions,
                verdict.hints,
                paused,
            )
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
        by_owner: Option<bool>,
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
                cache_breakpoints: vec![],
                effort: None,
            };
            let request = RoutingRequest::new(chat, "assistant").with_context(CallContext {
                employee_id: None,
                task_id: None,
                purpose: Some("assistant".into()),
                by_owner,
                ..Default::default()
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
            let mut hints = Vec::new();
            let mut feedback = Vec::new();
            for (id, name, args) in &calls {
                match action::interpret(name, args, &refs, text) {
                    Interpretation::Decided(d) => {
                        decisions.push(d);
                        hints.push(routing::hint(name, args, &refs, text));
                        feedback.push((id.clone(), None));
                    }
                    Interpretation::Malformed(why) => feedback.push((id.clone(), Some(why))),
                }
            }
            if feedback.iter().all(|(_, problem)| problem.is_none()) || !decisions.is_empty() {
                return Ok(ModelVerdict {
                    decisions,
                    hints,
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
        hints: Vec<RouteHint>,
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
        let mut delegates: Vec<(Delegate, Option<RouteHint>)> = decisions
            .iter()
            .enumerate()
            .filter_map(|(i, d)| match d {
                Decision::Delegate(d) => Some((d.clone(), hints.get(i).cloned())),
                _ => None,
            })
            .collect();
        if delegates.len() > 1 {
            delegates.truncate(self.inner.config.max_split);
            return self
                .propose(conversation, request, delegates, ProposalReason::Split)
                .await;
        }
        if let Some((d, hint)) = delegates.pop() {
            // Unsure where it belongs: ask the owner rather than guess.
            if let Some(h) = hint
                .as_ref()
                .filter(|h| h.confidence == routing::RouteConfidence::Low)
            {
                return self.ask_which_company(conversation, request, d, h).await;
            }
            if paused {
                return self
                    .propose(
                        conversation,
                        request,
                        vec![(d, hint)],
                        ProposalReason::Paused,
                    )
                    .await;
            }
            let hour_ago = self.now() - TimeDelta::hours(1);
            let sent = self.inner.store.delegations_since(hour_ago).await?;
            if sent >= i64::from(self.inner.config.max_delegations_per_hour) {
                return self
                    .propose(
                        conversation,
                        request,
                        vec![(d, hint)],
                        ProposalReason::RateLimit,
                    )
                    .await;
            }
            let route = RouteInput::from_hint(hint.as_ref(), &d);
            return self.delegate(conversation, Some(request), &d, route).await;
        }
        // Refusals and delegations were handled above: the first decision
        // is the one acted on, and its hint is the first.
        let first_hint = hints.into_iter().next();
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
                self.record_clarification(conversation, request, question, first_hint)
                    .await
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
}
