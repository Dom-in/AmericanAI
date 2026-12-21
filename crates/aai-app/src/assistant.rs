//! The main assistant, as the desktop uses it: the owner's one conversation
//! that delegates work to companies and reports back (crate `aai-assistant`).
//!
//! Reading is open to the signed-in session. Anything that can create work
//! (sending a message, confirming a proposal, choosing a company for a
//! waiting request, a staffing review, switching "pause automatic")
//! is a human decision: `actor` comes from the signed-in session, the
//! security service authorises it as `task.create` and records it in the
//! audit trail, and nothing that calls a model runs while the emergency stop
//! is engaged.

mod staff;

pub use staff::{AcceptChoices, parse_schedule};

use crate::AppCore;
use aai_assistant::{
    AssistantMessage, ClarificationId, Conversation, ConversationId, DelegationView, Proposal,
    ProposalId, StaffReview, Today, TurnOutcome,
};
use aai_core::id::CompanyId;
use aai_core::{CoreError, CoreResult};
use aai_security::{Action, Actor, Resource};
use serde::{Deserialize, Serialize};
use serde_json::json;

/// The main conversation, its newest messages and the pause switch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssistantThread {
    pub conversation: Conversation,
    /// Oldest first.
    pub messages: Vec<AssistantMessage>,
    /// "Pause automatic": the assistant only proposes.
    pub paused: bool,
}

/// How many messages the thread shows when the caller does not say.
pub const ASSISTANT_THREAD_DEFAULT: u32 = 200;

impl AppCore {
    /// The main conversation (created on first use) with its newest `limit` messages.
    pub async fn assistant_thread(&self, limit: Option<u32>) -> CoreResult<AssistantThread> {
        let conversation = self.assistant.main_conversation().await?;
        let messages = self
            .assistant
            .messages(conversation.id, limit.unwrap_or(ASSISTANT_THREAD_DEFAULT))
            .await?;
        Ok(AssistantThread {
            conversation,
            messages,
            paused: self.assistant.paused().await?,
        })
    }

    /// Delegations with where each stands; `open_only` keeps those still followed.
    pub async fn assistant_delegations(&self, open_only: bool) -> CoreResult<Vec<DelegationView>> {
        self.assistant.delegation_views(open_only).await
    }

    /// Proposals, oldest first: only open ones, or every one with its decision.
    pub async fn assistant_proposals(&self, open_only: bool) -> CoreResult<Vec<Proposal>> {
        self.assistant.proposals(open_only).await
    }

    /// The Today panel: what needs the owner, what runs, what got done today.
    pub async fn assistant_today(&self) -> CoreResult<Today> {
        self.assistant.today().await
    }

    /// One owner message. The assistant may create a task or start a plan in
    /// any company, so the owner must be allowed to create work.
    pub async fn assistant_send(
        &self,
        actor: &Actor,
        conversation: ConversationId,
        text: &str,
    ) -> CoreResult<TurnOutcome> {
        self.ensure_running()?;
        self.authorise_assistant(
            actor,
            &Resource::App,
            json!({ "assistant": "send", "conversation": conversation, "chars": text.chars().count() }),
        )
        .await?;
        self.assistant
            .send_by(conversation, text, crate::chat::clicked_by_owner(actor))
            .await
    }

    /// Carry out a proposal: authorised for every company it sends work to.
    pub async fn assistant_confirm_proposal(
        &self,
        actor: &Actor,
        id: ProposalId,
    ) -> CoreResult<Vec<AssistantMessage>> {
        self.ensure_running()?;
        let proposal = self.assistant.proposal(id).await?;
        if proposal.actions.is_empty() {
            return Err(CoreError::Invalid("this proposal sends nothing".into()));
        }
        for action in &proposal.actions {
            self.authorise_assistant(
                actor,
                &Resource::Task {
                    company: action.company,
                    task: None,
                },
                json!({ "assistant": "confirm_proposal", "proposal": id, "kind": action.kind, "title": action.title }),
            )
            .await?;
        }
        self.assistant.confirm_proposal(id).await
    }

    /// Answer "which company?" for a waiting request: the request is then
    /// delegated to `company`, so it is authorised and recorded as creating
    /// work there.
    pub async fn assistant_choose_company(
        &self,
        actor: &Actor,
        id: ClarificationId,
        company: CompanyId,
    ) -> CoreResult<Vec<AssistantMessage>> {
        self.ensure_running()?;
        self.authorise_assistant(
            actor,
            &Resource::Task {
                company,
                task: None,
            },
            json!({ "assistant": "choose_company", "clarification": id, "company": company }),
        )
        .await?;
        self.assistant.choose_company(id, company).await
    }

    /// Review a company's staffing now (a model call over that company).
    pub async fn assistant_review_company(
        &self,
        actor: &Actor,
        company: CompanyId,
    ) -> CoreResult<StaffReview> {
        self.ensure_running()?;
        self.authorise_assistant(
            actor,
            &Resource::Task {
                company,
                task: None,
            },
            json!({ "assistant": "review_company", "company": company }),
        )
        .await?;
        self.assistant.review_company(company).await
    }

    /// Turn a proposal down; nothing is created.
    pub async fn assistant_dismiss_proposal(&self, id: ProposalId) -> CoreResult<()> {
        self.assistant.dismiss_proposal(id).await
    }

    /// Switch "pause automatic"; returns the switch as stored. Turning it off
    /// lets the assistant create work on its own, so it is authorised like
    /// creating work.
    pub async fn assistant_set_pause(&self, actor: &Actor, paused: bool) -> CoreResult<bool> {
        self.authorise_assistant(
            actor,
            &Resource::App,
            json!({ "assistant": "pause", "paused": paused }),
        )
        .await?;
        self.assistant.set_paused(paused).await?;
        self.assistant.paused().await
    }

    /// Authorise and record an assistant step as `task.create`, and remember
    /// the owner so plans the assistant starts are requested by them.
    async fn authorise_assistant(
        &self,
        actor: &Actor,
        resource: &Resource,
        details: serde_json::Value,
    ) -> CoreResult<()> {
        self.security
            .require_and_record(actor, Action::TaskCreate, resource, details)
            .await?;
        let human = actor.human().ok_or_else(|| {
            CoreError::PermissionDenied(
                "the assistant takes requests from a signed-in person".into(),
            )
        })?;
        *self
            .assistant_owner
            .write()
            .unwrap_or_else(|p| p.into_inner()) = Some(human.user_id().to_string());
        Ok(())
    }
}
