//! Chat turns: one user message (or a regeneration) answered by one streamed
//! model reply, persisted in the conversation.
//!
//! The account and model are chosen per turn, so a thread can move between
//! providers at any point. The caller receives [`TurnEvent`]s through a sink;
//! nothing here knows how those reach a user interface.

use crate::AppCore;
use crate::attachments::AttachmentId;
use crate::change_audit::ChangeRecord;
use crate::conversations::{
    Conversation, ConversationId, ConversationMessage, DEFAULT_TITLE, ReplyMeta, TurnError,
    title_from,
};
use crate::thinking::ThinkingScope;
use aai_core::id::AccountId;
use aai_core::{CoreError, CoreResult};
use aai_gateway::{
    CallContext, ChatRequest, ContentPart, FailureClass, GatewayError, Message, ProviderAccount,
    ProviderError, Role, StreamEvent,
};
use aai_router::{ModelPreferences, RouterError, RoutingRequest};
use aai_security::{Action, Actor, Resource};
use futures::StreamExt;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Instant;
use tokio::sync::watch;

#[derive(Debug, Clone, Deserialize)]
pub struct TurnRequest {
    /// Caller-chosen id, used to cancel this turn.
    pub request_id: String,
    pub conversation_id: ConversationId,
    /// The new user message. `None` regenerates the reply to the last user message.
    pub text: Option<String>,
    pub account_id: AccountId,
    pub model_id: String,
    /// Files picked for the new message (see `attachments`). They go to
    /// `account_id` only: no other account is tried for this turn.
    #[serde(default)]
    pub attachments: Vec<AttachmentId>,
    /// The person was told that files already in the conversation go to
    /// `account_id` for the first time. Without it such a turn is refused.
    #[serde(default)]
    pub older_files_ok: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CancelReason {
    /// The user stopped this reply.
    User,
    /// The global emergency stop was engaged.
    EmergencyStop,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum TurnEvent {
    /// The turn was accepted and the request is about to be sent.
    Started {
        conversation: Conversation,
        user_message: Option<ConversationMessage>,
    },
    Delta {
        text: String,
    },
    Completed {
        message: ConversationMessage,
    },
    /// The provider failed. `message.error` carries the classified failure.
    Failed {
        message: ConversationMessage,
    },
    /// Stopped before completion. `message` holds whatever text had arrived.
    Cancelled {
        message: ConversationMessage,
        reason: CancelReason,
    },
}

/// In-flight turns by request id: their conversation and cancel signal.
type TurnMap = HashMap<String, (ConversationId, watch::Sender<Option<CancelReason>>)>;

/// Turns currently in flight, so they can be cancelled from elsewhere.
#[derive(Clone, Default)]
pub(crate) struct TurnRegistry {
    inner: Arc<Mutex<TurnMap>>,
}

pub(crate) struct TurnGuard {
    registry: TurnRegistry,
    request_id: String,
}

impl Drop for TurnGuard {
    fn drop(&mut self) {
        self.registry.lock().remove(&self.request_id);
    }
}

impl TurnRegistry {
    fn lock(&self) -> std::sync::MutexGuard<'_, TurnMap> {
        // The map holds no invariants a panicking holder could break.
        self.inner.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub(crate) fn register(
        &self,
        request_id: &str,
        conversation: ConversationId,
    ) -> CoreResult<(watch::Receiver<Option<CancelReason>>, TurnGuard)> {
        if request_id.trim().is_empty() {
            return Err(CoreError::Invalid("request id is required".into()));
        }
        let mut map = self.lock();
        if map.contains_key(request_id) {
            return Err(CoreError::Conflict(format!(
                "request {request_id} is already running"
            )));
        }
        if map.values().any(|(c, _)| *c == conversation) {
            return Err(CoreError::Conflict(
                "this conversation is already generating a reply".into(),
            ));
        }
        let (tx, rx) = watch::channel(None);
        map.insert(request_id.to_string(), (conversation, tx));
        Ok((
            rx,
            TurnGuard {
                registry: self.clone(),
                request_id: request_id.to_string(),
            },
        ))
    }

    pub(crate) fn cancel(&self, request_id: &str, reason: CancelReason) -> bool {
        match self.lock().get(request_id) {
            Some((_, tx)) => tx.send(Some(reason)).is_ok(),
            None => false,
        }
    }

    pub(crate) fn cancel_all(&self, reason: CancelReason) -> usize {
        self.lock()
            .values()
            .filter(|(_, tx)| tx.send(Some(reason)).is_ok())
            .count()
    }

    pub(crate) fn active(&self) -> usize {
        self.lock().len()
    }
}

async fn cancelled(rx: &mut watch::Receiver<Option<CancelReason>>) -> CancelReason {
    loop {
        let current = *rx.borrow_and_update();
        if let Some(reason) = current {
            return reason;
        }
        if rx.changed().await.is_err() {
            // Sender gone without cancelling: this turn can no longer be cancelled.
            std::future::pending::<()>().await;
        }
    }
}

/// Build the provider-neutral request from stored history. Failed and empty
/// rows are left out; everything else is sent regardless of which model wrote it.
pub fn build_request(
    conversation: &Conversation,
    history: &[ConversationMessage],
    model_id: &str,
) -> ChatRequest {
    ChatRequest {
        model: model_id.to_string(),
        system: conversation.system_prompt.clone(),
        messages: history
            .iter()
            .filter(|m| m.is_sendable())
            .map(|m| Message {
                role: m.role,
                content: m.content.clone(),
            })
            .collect(),
        ..Default::default()
    }
}

/// Classify a gateway failure for display. Storage failures are not turn
/// failures: they are returned as errors by [`AppCore::run_turn`].
pub fn classify(e: &GatewayError) -> TurnError {
    match e {
        GatewayError::Provider(p) => TurnError {
            kind: p.kind().to_string(),
            class: class_str(p.class()).to_string(),
            message: p.to_string(),
            retry_after_secs: p.retry_after().map(|d| d.as_secs()),
        },
        GatewayError::Secret(s) => TurnError {
            kind: "credential_store".into(),
            class: "account_unavailable".into(),
            message: s.to_string(),
            retry_after_secs: None,
        },
        GatewayError::Invalid(m) => TurnError {
            kind: "invalid_request".into(),
            class: "fatal".into(),
            message: m.clone(),
            retry_after_secs: None,
        },
        other => TurnError {
            kind: "internal".into(),
            class: "fatal".into(),
            message: other.to_string(),
            retry_after_secs: None,
        },
    }
}

fn class_str(c: FailureClass) -> &'static str {
    match c {
        FailureClass::Transient => "transient",
        FailureClass::AccountUnavailable => "account_unavailable",
        FailureClass::ModelIncompatible => "model_incompatible",
        FailureClass::Fatal => "fatal",
    }
}

fn text_parts(text: &str) -> Vec<ContentPart> {
    if text.is_empty() {
        vec![]
    } else {
        vec![ContentPart::Text {
            text: text.to_string(),
        }]
    }
}

/// Who clicked, for [`CallContext::by_owner`]: whether a person asking is the
/// owner; `None` when no person asked.
pub(crate) fn clicked_by_owner(actor: &Actor) -> Option<bool> {
    match actor {
        Actor::Human(h) => Some(h.role() == aai_security::Role::Owner),
        Actor::Device(_) => Some(false),
        Actor::Employee(_) | Actor::System => None,
    }
}

impl AppCore {
    /// Run one chat turn to its end, emitting progress through `sink`, as the
    /// application itself. Only the tests use it; people go through
    /// [`Self::run_turn_as`].
    ///
    /// Returns the assistant message that was persisted, whatever the outcome:
    /// a completed reply, a classified provider failure (`error` set) or a
    /// stopped partial reply (`reply.cancelled`). `Err` is reserved for turns
    /// that could not start or could not be recorded.
    #[cfg(test)]
    pub(crate) async fn run_turn<F>(
        &self,
        req: TurnRequest,
        sink: F,
    ) -> CoreResult<ConversationMessage>
    where
        F: FnMut(TurnEvent) + Send,
    {
        self.run_turn_as(&Actor::System, req, sink).await
    }

    /// Run one chat turn for `actor`, who may also send files.
    ///
    /// Model chats are the owner's own and spend the owner's accounts, so a
    /// person needs both `owner_data.view` and `settings.change` (owner and
    /// admin); a refusal is audited before anything about the conversation
    /// is looked up. Only the application itself (`Actor::System`, never
    /// reachable from the webview) runs a turn without that check.
    pub async fn run_turn_as<F>(
        &self,
        actor: &Actor,
        req: TurnRequest,
        mut sink: F,
    ) -> CoreResult<ConversationMessage>
    where
        F: FnMut(TurnEvent) + Send,
    {
        if !matches!(actor, Actor::System) {
            for action in [Action::OwnerDataView, Action::SettingsChange] {
                self.security.require(actor, action, &Resource::App).await?;
            }
        }
        self.ensure_running()?;
        let store = self.conversations();
        let conv_id = req.conversation_id;
        let conversation = store
            .get(conv_id)
            .await?
            .ok_or_else(|| CoreError::not_found("conversation", conv_id))?;
        let account = self.gateway.account(req.account_id).await?;
        if !account.enabled {
            return Err(CoreError::Invalid(format!(
                "account \"{}\" is disabled",
                account.display_name
            )));
        }
        let by_owner = clicked_by_owner(actor);
        if account.provider.is_personal_plan() && by_owner == Some(false) {
            return Err(CoreError::PermissionDenied(
                aai_gateway::PLAN_IS_THE_OWNERS.into(),
            ));
        }
        let model_id = req.model_id.trim().to_string();
        if model_id.is_empty() {
            return Err(CoreError::Invalid("a model must be chosen".into()));
        }
        let (mut cancel_rx, _guard) = {
            let _not_compacting = self.work.starts.read().await;
            self.turns.register(&req.request_id, conv_id)?
        };

        if !req.older_files_ok {
            self.require_told_about_files(conv_id, &account, &model_id)
                .await?;
        }
        let user_message = match &req.text {
            Some(text) => {
                if text.trim().is_empty() && req.attachments.is_empty() {
                    return Err(CoreError::Invalid("message is empty".into()));
                }
                let by = actor.human().map(|h| h.user_id());
                let files = self
                    .files_to_send(by, &req.attachments, &account, &model_id)
                    .await?;
                if conversation.message_count == 0 && conversation.title == DEFAULT_TITLE {
                    let title = match files.first() {
                        Some(file) if text.trim().is_empty() => &file.name,
                        _ => text,
                    };
                    store.rename(conv_id, &title_from(title)).await?;
                }
                Some(match by.filter(|_| !files.is_empty()) {
                    Some(by) => {
                        store
                            .append_with_files(conv_id, text_parts(text), &req.attachments, by)
                            .await?
                    }
                    None => {
                        store
                            .append(conv_id, Role::User, text_parts(text), None, None)
                            .await?
                    }
                })
            }
            None if !req.attachments.is_empty() => {
                return Err(CoreError::Invalid(
                    "files can only be sent with a new message".into(),
                ));
            }
            None => {
                store.trim_trailing_replies(conv_id).await?;
                None
            }
        };
        store.set_model(conv_id, account.id, &model_id).await?;
        let mut history = store.messages(conv_id).await?;
        if history.last().is_none_or(|m| m.role != Role::User) {
            return Err(CoreError::Invalid(
                "there is no user message to answer".into(),
            ));
        }
        let conversation = store
            .get(conv_id)
            .await?
            .ok_or_else(|| CoreError::not_found("conversation", conv_id))?;
        let files = self
            .add_files_to(&mut history, conv_id, &account, &model_id)
            .await?;
        if !files.sent.is_empty() {
            self.record_change(
                actor,
                ChangeRecord::new("attachment.send", "conversation")
                    .id(conv_id)
                    .details(serde_json::json!({
                        "files": files.sent,
                        "provider": account.provider,
                        "account_id": account.id,
                        "model": model_id,
                    })),
            )
            .await;
        }
        let mut chat_req = build_request(&conversation, &history, &model_id);
        chat_req.effort = self
            .thinking()
            .get(ThinkingScope::Conversation(conv_id))
            .await?;
        sink(TurnEvent::Started {
            conversation,
            user_message,
        });

        // The conversation's account and model are tried first; if they cannot
        // serve, the router falls back by account priority, each account's
        // preferred model, health and monthly limit.
        let ctx = CallContext {
            purpose: Some("chat".into()),
            by_owner,
            ..Default::default()
        };
        let routing = RoutingRequest::new(chat_req, "chat")
            .with_preferences(ModelPreferences {
                pinned_account: Some(account.id),
                pinned_model: Some(model_id.clone()),
                // The owner was told where the files go; nobody else gets them.
                excluded_accounts: files.excluded_accounts,
                ..Default::default()
            })
            .with_context(ctx);
        let started = Instant::now();
        let mut text = String::new();
        // The account and model that actually answer; the chosen ones until the router says otherwise.
        let mut served = (account.clone(), model_id.clone());

        let outcome = tokio::select! {
            biased;
            reason = cancelled(&mut cancel_rx) => Outcome::Cancelled(reason),
            routed = self.router.chat_stream(&routing) => match routed {
                Err(e) => Outcome::Failed(Box::new(e)),
                Ok(routed) => {
                    if routed.account_id != account.id || routed.model_id != model_id {
                        served = (self.gateway.account(routed.account_id).await?, routed.model_id.clone());
                    }
                    let mut stream = routed.stream;
                    loop {
                        tokio::select! {
                            biased;
                            reason = cancelled(&mut cancel_rx) => break Outcome::Cancelled(reason),
                            next = stream.next() => match next {
                                Some(Ok(StreamEvent::TextDelta { text: delta })) => {
                                    text.push_str(&delta);
                                    sink(TurnEvent::Delta { text: delta });
                                }
                                Some(Ok(StreamEvent::Completed { response })) => break Outcome::Completed(Box::new(response)),
                                Some(Err(e)) => break Outcome::Failed(Box::new(RouterError::Gateway(e.into()))),
                                None => break Outcome::Failed(Box::new(RouterError::Gateway(ProviderError::Decode("the stream ended before the reply was complete".into()).into()))),
                            },
                        }
                    }
                }
            },
        };
        let fell_back = served.0.id != account.id || served.1 != model_id;
        let chosen_label = format!("{} / {}", account.display_name, model_id);
        let (account, model_id) = served;
        let latency_ms = started.elapsed().as_millis() as u64;
        let meta = |cancelled: bool| ReplyMeta {
            account_id: account.id,
            account_name: account.display_name.clone(),
            provider: account.provider,
            model_id: model_id.clone(),
            input_tokens: None,
            output_tokens: None,
            cost_usd: None,
            pricing_source: None,
            latency_ms,
            stop_reason: None,
            cancelled,
            fallback_from: fell_back.then(|| chosen_label.clone()),
        };

        match outcome {
            Outcome::Completed(response) => {
                let pricing = self.model_pricing(&account, &model_id).await?;
                let reply = ReplyMeta {
                    input_tokens: response.usage.input_tokens,
                    output_tokens: response.usage.output_tokens,
                    cost_usd: pricing.as_ref().and_then(|p| p.cost(response.usage)),
                    pricing_source: pricing.map(|p| p.source),
                    stop_reason: Some(response.stop_reason),
                    ..meta(false)
                };
                let message = store
                    .append(
                        conv_id,
                        Role::Assistant,
                        response.message.content,
                        Some(reply),
                        None,
                    )
                    .await?;
                sink(TurnEvent::Completed {
                    message: message.clone(),
                });
                Ok(message)
            }
            Outcome::Failed(e) => {
                let error = match *e {
                    RouterError::Storage(s) => return Err(s.into()),
                    RouterError::Gateway(
                        g @ (GatewayError::Storage(_) | GatewayError::AccountNotFound(_)),
                    ) => return Err(g.into()),
                    other => self.classify_routing(&other, account.id).await,
                };
                // Keep any text that arrived before the failure visible, but the
                // error marks the row as never-to-be-sent.
                let message = store
                    .append(
                        conv_id,
                        Role::Assistant,
                        text_parts(&text),
                        Some(meta(false)),
                        Some(error),
                    )
                    .await?;
                sink(TurnEvent::Failed {
                    message: message.clone(),
                });
                Ok(message)
            }
            Outcome::Cancelled(reason) => {
                // Dropping the provider stream aborts the request. The provider
                // never reported usage for it, so none is recorded or shown.
                let message = store
                    .append(
                        conv_id,
                        Role::Assistant,
                        text_parts(&text),
                        Some(meta(true)),
                        None,
                    )
                    .await?;
                sink(TurnEvent::Cancelled {
                    message: message.clone(),
                    reason,
                });
                Ok(message)
            }
        }
    }

    /// Stop a running turn. Returns `false` when no such turn is running (it may have just finished).
    pub fn cancel_turn(&self, request_id: &str) -> bool {
        self.turns.cancel(request_id, CancelReason::User)
    }

    /// Number of chat turns currently generating.
    pub fn active_turns(&self) -> usize {
        self.turns.active()
    }

    /// Classify a routed turn's failure for display.
    async fn classify_routing(&self, e: &RouterError, chosen: AccountId) -> TurnError {
        match e {
            RouterError::Gateway(g) => classify(g),
            RouterError::Fatal { error, .. } => classify(&GatewayError::Provider(error.clone())),
            RouterError::Exhausted { attempts, .. } => {
                // Every candidate failed. Report the last provider failure, and
                // how long the chosen account is resting, if it is.
                let kind = attempts
                    .iter()
                    .rev()
                    .find_map(|a| a.error_kind.clone())
                    .unwrap_or_else(|| "internal".into());
                let now = aai_core::now();
                // Only a hint for the reply: if the account cannot be read the
                // hint is left out; the turn's own error is what gets reported.
                let retry_after_secs = self
                    .gateway
                    .account(chosen)
                    .await
                    .ok()
                    .and_then(|a| a.health.unavailable_until)
                    .filter(|until| *until > now)
                    .map(|until| (until - now).num_seconds().max(1) as u64);
                TurnError {
                    kind,
                    class: "transient".into(),
                    message: e.to_string(),
                    retry_after_secs,
                }
            }
            // The employee's walk found nothing usable: the same failure as no
            // route, so the chat shows it in the owner's language (the list of
            // options and reasons stays in `message`).
            RouterError::NoRoute(_)
            | RouterError::OptionsExhausted(_)
            | RouterError::NoEligibleOption(_) => TurnError {
                kind: "no_route".into(),
                class: "account_unavailable".into(),
                message: e.to_string(),
                retry_after_secs: None,
            },
            other => TurnError {
                kind: "invalid_request".into(),
                class: "fatal".into(),
                message: other.to_string(),
                retry_after_secs: None,
            },
        }
    }

    async fn model_pricing(
        &self,
        account: &ProviderAccount,
        model_id: &str,
    ) -> CoreResult<Option<aai_gateway::Pricing>> {
        let models = self.gateway.models(Some(account.id)).await?;
        Ok(models
            .into_iter()
            .find(|m| m.info.model_id == model_id)
            .and_then(|m| m.info.pricing))
    }
}

enum Outcome {
    Completed(Box<aai_gateway::ChatResponse>),
    Failed(Box<RouterError>),
    Cancelled(CancelReason),
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::conversations::NewConversation;
    use aai_gateway::{MockProvider, MockStep, NewAccount, ProviderKind};
    use async_trait::async_trait;
    use std::sync::Arc;

    async fn mock_account(core: &AppCore, name: &str) -> ProviderAccount {
        let a = core
            .gateway
            .add_account(NewAccount {
                provider: ProviderKind::Mock,
                display_name: name.into(),
                base_url: None,
                api_key: None,
                account_group: None,
                priority: None,
                monthly_limit_usd: None,
            })
            .await
            .unwrap();
        core.gateway.discover_models(a.id).await.unwrap();
        a
    }

    fn turn(
        conv: ConversationId,
        account: AccountId,
        model: &str,
        text: Option<&str>,
    ) -> TurnRequest {
        TurnRequest {
            request_id: uuid::Uuid::now_v7().to_string(),
            conversation_id: conv,
            text: text.map(str::to_string),
            account_id: account,
            model_id: model.into(),
            attachments: vec![],
            older_files_ok: false,
        }
    }

    #[tokio::test]
    async fn a_turn_streams_persists_and_reports_measured_usage() {
        let core = AppCore::open_in_memory().await.unwrap();
        let a = mock_account(&core, "Demo").await;
        let c = core
            .conversations()
            .create(NewConversation::default())
            .await
            .unwrap();
        let mut events = vec![];
        let reply = core
            .run_turn(
                turn(c.id, a.id, "mock-fast", Some("hello there world")),
                |e| events.push(e),
            )
            .await
            .unwrap();

        assert_eq!(
            reply.text(),
            format!("[mock:mock-fast] {}", aai_gateway::TRIAL_REPLY)
        );
        let meta = reply.reply.clone().unwrap();
        assert_eq!(meta.provider, ProviderKind::Mock);
        assert_eq!(meta.output_tokens, Some(8));
        assert_eq!(meta.cost_usd, Some(0.0), "mock pricing is zero and known");
        assert!(matches!(
            events.first(),
            Some(TurnEvent::Started {
                user_message: Some(_),
                ..
            })
        ));
        assert!(matches!(events.last(), Some(TurnEvent::Completed { .. })));
        let streamed: String = events
            .iter()
            .filter_map(|e| {
                if let TurnEvent::Delta { text } = e {
                    Some(text.as_str())
                } else {
                    None
                }
            })
            .collect();
        assert_eq!(streamed, reply.text());

        let thread = core.conversation_thread(c.id).await.unwrap();
        assert_eq!(thread.messages.len(), 2);
        assert_eq!(thread.conversation.title, "hello there world");
        assert_eq!(thread.conversation.model_id.as_deref(), Some("mock-fast"));
        assert_eq!(core.active_turns(), 0);
    }

    #[tokio::test]
    async fn a_conversation_continues_on_a_different_account_and_model() {
        let core = AppCore::open_in_memory().await.unwrap();
        let first = mock_account(&core, "First").await;
        let second = mock_account(&core, "Second").await;
        let recorder = MockProvider::new(&["mock-smart"]);
        core.gateway
            .install_provider(second.id, Arc::new(recorder.clone()));
        let c = core
            .conversations()
            .create(NewConversation::default())
            .await
            .unwrap();

        core.run_turn(
            turn(c.id, first.id, "mock-fast", Some("question one")),
            |_| {},
        )
        .await
        .unwrap();
        let reply = core
            .run_turn(
                turn(c.id, second.id, "mock-smart", Some("question two")),
                |_| {},
            )
            .await
            .unwrap();

        assert_eq!(reply.reply.unwrap().account_name, "Second");
        // The second provider received the whole thread, including the first provider's answer.
        let sent = recorder.requests().pop().unwrap();
        let texts: Vec<String> = sent.messages.iter().map(Message::text).collect();
        assert_eq!(
            texts,
            vec![
                "question one".to_string(),
                format!("[mock:mock-fast] {}", aai_gateway::TRIAL_REPLY),
                "question two".to_string()
            ]
        );
        assert_eq!(sent.model, "mock-smart");
    }

    #[tokio::test]
    async fn provider_failures_are_classified_persisted_and_excluded_from_later_requests() {
        let core = AppCore::open_in_memory().await.unwrap();
        let a = mock_account(&core, "Flaky").await;
        let mock = MockProvider::new(&["mock-fast"]);
        mock.push(MockStep::Fail(ProviderError::RateLimited {
            retry_after: Some(std::time::Duration::from_secs(30)),
        }));
        core.gateway.install_provider(a.id, Arc::new(mock.clone()));
        let c = core
            .conversations()
            .create(NewConversation::default())
            .await
            .unwrap();

        let mut events = vec![];
        let failed = core
            .run_turn(turn(c.id, a.id, "mock-fast", Some("first")), |e| {
                events.push(e)
            })
            .await
            .unwrap();
        let err = failed.error.clone().unwrap();
        assert_eq!(
            (err.kind.as_str(), err.class.as_str()),
            ("rate_limited", "transient")
        );
        assert!(
            err.retry_after_secs.is_some_and(|s| (1..=30).contains(&s)),
            "the account's cooldown is reported: {err:?}"
        );
        assert!(matches!(events.last(), Some(TurnEvent::Failed { .. })));

        // While the account is cooling down the router will not send to it.
        let cooling = core
            .run_turn(turn(c.id, a.id, "mock-fast", None), |_| {})
            .await
            .unwrap();
        assert_eq!(cooling.error.unwrap().kind, "no_route");
        assert_eq!(
            mock.requests().len(),
            1,
            "nothing was sent during the cooldown"
        );
        // As the owner's "reset health" does: the account and its breakers.
        core.gateway.reset_health(a.id).await.unwrap();
        core.router.clear_account_breakers(a.id).await.unwrap();

        // Regenerating replaces the failed row instead of stacking another one.
        let retried = core
            .run_turn(turn(c.id, a.id, "mock-fast", None), |_| {})
            .await
            .unwrap();
        assert!(retried.error.is_none(), "{:?}", retried.error);
        let thread = core.conversation_thread(c.id).await.unwrap();
        assert_eq!(thread.messages.len(), 2);
        assert_eq!(mock.requests().last().unwrap().messages.len(), 1);
    }

    #[tokio::test]
    async fn a_turn_falls_back_to_another_account_when_the_chosen_one_is_out_of_quota() {
        let core = AppCore::open_in_memory().await.unwrap();
        let first = mock_account(&core, "First").await;
        let second = mock_account(&core, "Second").await;
        let failing = MockProvider::new(&["mock-fast", "mock-smart"]);
        failing.push(MockStep::Fail(ProviderError::QuotaExhausted(
            "monthly quota used up".into(),
        )));
        core.gateway.install_provider(first.id, Arc::new(failing));
        let c = core
            .conversations()
            .create(NewConversation::default())
            .await
            .unwrap();

        let reply = core
            .run_turn(turn(c.id, first.id, "mock-fast", Some("hello")), |_| {})
            .await
            .unwrap();
        assert!(reply.error.is_none(), "{:?}", reply.error);
        let meta = reply.reply.unwrap();
        assert_eq!(
            meta.account_name, "Second",
            "the reply names the account that really answered"
        );
        assert_eq!(meta.fallback_from.as_deref(), Some("First / mock-fast"));
        let _ = second;
    }

    #[tokio::test]
    async fn an_account_over_its_monthly_limit_is_not_used() {
        let core = AppCore::open_in_memory().await.unwrap();
        let a = mock_account(&core, "Capped").await;
        // Mock pricing is zero, so a zero limit is reached at once.
        core.gateway
            .update_account(
                a.id,
                aai_gateway::AccountPatch {
                    monthly_limit_usd: Some(Some(0.0)),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        let c = core
            .conversations()
            .create(NewConversation::default())
            .await
            .unwrap();
        let reply = core
            .run_turn(turn(c.id, a.id, "mock-fast", Some("hello")), |_| {})
            .await
            .unwrap();
        assert_eq!(reply.error.map(|e| e.kind), Some("no_route".to_string()));
    }

    /// A provider whose stream emits one delta and then never finishes.
    struct Stalled;

    #[async_trait]
    impl aai_gateway::ModelProvider for Stalled {
        async fn list_models(&self) -> aai_gateway::ProviderResult<Vec<aai_gateway::ModelInfo>> {
            Ok(vec![])
        }
        async fn chat(
            &self,
            _: &ChatRequest,
        ) -> aai_gateway::ProviderResult<aai_gateway::ChatResponse> {
            Err(ProviderError::Unsupported("stream only".into()))
        }
        async fn chat_stream(
            &self,
            _: &ChatRequest,
        ) -> aai_gateway::ProviderResult<aai_gateway::EventStream> {
            let first = futures::stream::iter([Ok(StreamEvent::TextDelta {
                text: "partial ".into(),
            })]);
            Ok(first.chain(futures::stream::pending()).boxed())
        }
    }

    async fn wait_for_delta(rx: &mut tokio::sync::mpsc::UnboundedReceiver<TurnEvent>) {
        loop {
            match tokio::time::timeout(std::time::Duration::from_secs(5), rx.recv()).await {
                Ok(Some(TurnEvent::Delta { .. })) => return,
                Ok(Some(_)) => continue,
                other => panic!("turn did not start streaming: {other:?}"),
            }
        }
    }

    #[tokio::test]
    async fn stopping_a_reply_keeps_the_partial_text_and_frees_the_conversation() {
        let core = AppCore::open_in_memory().await.unwrap();
        let a = mock_account(&core, "Slow").await;
        core.gateway.install_provider(a.id, Arc::new(Stalled));
        let c = core
            .conversations()
            .create(NewConversation::default())
            .await
            .unwrap();
        let req = turn(c.id, a.id, "mock-fast", Some("go"));
        let request_id = req.request_id.clone();
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let task = tokio::spawn({
            let core = core.clone();
            async move { core.run_turn(req, move |e| drop(tx.send(e))).await }
        });
        wait_for_delta(&mut rx).await;

        // A second turn on the same conversation is refused while one is generating.
        let busy = core
            .run_turn(turn(c.id, a.id, "mock-fast", Some("again")), |_| {})
            .await;
        assert!(matches!(busy, Err(CoreError::Conflict(_))));

        assert!(core.cancel_turn(&request_id));
        let message = task.await.unwrap().unwrap();
        assert_eq!(message.text(), "partial ");
        let meta = message.reply.unwrap();
        assert!(meta.cancelled);
        assert_eq!(
            meta.output_tokens, None,
            "usage of a stopped reply is unknown, not invented"
        );
        assert_eq!(core.active_turns(), 0);
        assert!(!core.cancel_turn(&request_id));
    }

    #[tokio::test]
    async fn emergency_stop_halts_running_turns_and_blocks_new_ones() {
        let core = AppCore::open_in_memory().await.unwrap();
        let a = mock_account(&core, "Slow").await;
        core.gateway.install_provider(a.id, Arc::new(Stalled));
        let c = core
            .conversations()
            .create(NewConversation::default())
            .await
            .unwrap();
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let task = tokio::spawn({
            let (core, req) = (core.clone(), turn(c.id, a.id, "mock-fast", Some("go")));
            async move { core.run_turn(req, move |e| drop(tx.send(e))).await }
        });
        wait_for_delta(&mut rx).await;

        core.set_emergency_stop(true).await.unwrap();
        task.await.unwrap().unwrap();
        let mut last = None;
        while let Ok(e) = rx.try_recv() {
            last = Some(e);
        }
        assert!(matches!(
            last,
            Some(TurnEvent::Cancelled {
                reason: CancelReason::EmergencyStop,
                ..
            })
        ));

        let blocked = core
            .run_turn(turn(c.id, a.id, "mock-fast", Some("more")), |_| {})
            .await;
        assert!(blocked.is_err_and(|e| e.is_refused_for(aai_core::RefusalCode::EmergencyStop)));
        assert_eq!(
            core.conversation_thread(c.id).await.unwrap().messages.len(),
            2,
            "a blocked turn must not record the user message"
        );
    }

    #[tokio::test]
    async fn turns_need_an_enabled_account_a_model_and_something_to_answer() {
        let core = AppCore::open_in_memory().await.unwrap();
        let a = mock_account(&core, "Demo").await;
        let c = core
            .conversations()
            .create(NewConversation::default())
            .await
            .unwrap();
        assert!(matches!(
            core.run_turn(turn(c.id, a.id, "  ", Some("hi")), |_| {})
                .await,
            Err(CoreError::Invalid(_))
        ));
        assert!(matches!(
            core.run_turn(turn(c.id, a.id, "mock-fast", None), |_| {})
                .await,
            Err(CoreError::Invalid(_))
        ));
        assert!(matches!(
            core.run_turn(
                turn(ConversationId::new(), a.id, "mock-fast", Some("hi")),
                |_| {}
            )
            .await,
            Err(CoreError::NotFound { .. })
        ));
        core.gateway
            .update_account(
                a.id,
                aai_gateway::AccountPatch {
                    enabled: Some(false),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        assert!(matches!(
            core.run_turn(turn(c.id, a.id, "mock-fast", Some("hi")), |_| {})
                .await,
            Err(CoreError::Invalid(_))
        ));
        assert!(
            core.conversation_thread(c.id)
                .await
                .unwrap()
                .messages
                .is_empty()
        );
    }
}
