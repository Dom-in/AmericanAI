//! Asking the owner instead of guessing, and the routing history.
//!
//! A clarification is recorded whenever the assistant asks the owner
//! something: the model called `clarify`, named a company that is unknown
//! or ambiguous, or said it was unsure (`confidence: "low"`). Writing again
//! in the conversation answers it; when the request is known (an unsure or
//! unresolved delegation) the owner can instead pick a company, and the
//! request goes there with the owner recorded as the one who decided.

use crate::action::{self, Delegate, clip, owner_only};
use crate::model::*;
use crate::routing::*;
use crate::service::Assistant;
use crate::store::NewMessage;
use aai_core::id::CompanyId;
use aai_core::{CoreError, CoreResult};

impl Assistant {
    /// Post `question` and record it as a clarification.
    pub(crate) async fn record_clarification(
        &self,
        conversation: ConversationId,
        request: AssistantMessageId,
        question: String,
        hint: Option<RouteHint>,
    ) -> CoreResult<(Vec<AssistantMessage>, TurnAction)> {
        let hint = hint.unwrap_or_default();
        let mut c = Clarification {
            id: ClarificationId::new(),
            conversation_id: conversation,
            request_message_id: Some(request),
            message_id: None,
            topic: hint.topic.unwrap_or(ClarificationTopic::WhatIsWanted),
            question: question.clone(),
            candidates: hint.candidates.iter().map(CompanyChoice::from).collect(),
            suggested_company_id: None,
            reason: hint.reason,
            pending_action: hint.pending,
            status: ClarificationStatus::Awaiting,
            answer_message_id: None,
            delegation_id: None,
            created_at: self.now(),
            resolved_at: None,
        };
        let m = self
            .inner
            .store
            .insert_clarification(
                &mut c,
                NewMessage::assistant(MessageKind::Clarify, question),
            )
            .await?;
        self.emit(&m);
        Ok((vec![m], TurnAction::Clarified))
    }

    /// The model was unsure which company should take `d`: ask the owner,
    /// keeping the request ready to send wherever the owner picks.
    pub(crate) async fn ask_which_company(
        &self,
        conversation: ConversationId,
        request: AssistantMessageId,
        d: Delegate,
        hint: &RouteHint,
    ) -> CoreResult<(Vec<AssistantMessage>, TurnAction)> {
        let all: Vec<CompanyChoice> = self
            .companies()
            .await?
            .iter()
            .map(|(c, _)| CompanyChoice::from(c))
            .collect();
        let question = unsure_question(&d, hint.reason.as_deref(), &all);
        let mut c = Clarification {
            id: ClarificationId::new(),
            conversation_id: conversation,
            request_message_id: Some(request),
            message_id: None,
            topic: ClarificationTopic::WhichCompany,
            question: question.clone(),
            candidates: all,
            suggested_company_id: Some(d.company),
            reason: hint.reason.clone(),
            pending_action: Some(d),
            status: ClarificationStatus::Awaiting,
            answer_message_id: None,
            delegation_id: None,
            created_at: self.now(),
            resolved_at: None,
        };
        let m = self
            .inner
            .store
            .insert_clarification(
                &mut c,
                NewMessage::assistant(MessageKind::Clarify, question),
            )
            .await?;
        self.emit(&m);
        Ok((vec![m], TurnAction::Clarified))
    }

    // --- queries -------------------------------------------------------

    /// Clarifications oldest first, in every conversation: only those still
    /// awaiting the owner, or all of them.
    pub async fn clarifications(&self, awaiting_only: bool) -> CoreResult<Vec<Clarification>> {
        self.inner.store.clarifications(awaiting_only, None).await
    }

    /// Clarifications of one conversation, oldest first.
    pub async fn conversation_clarifications(
        &self,
        conversation: ConversationId,
        awaiting_only: bool,
    ) -> CoreResult<Vec<Clarification>> {
        self.inner
            .store
            .clarifications(awaiting_only, Some(conversation))
            .await
    }

    pub async fn clarification(&self, id: ClarificationId) -> CoreResult<Clarification> {
        self.inner
            .store
            .clarification(id)
            .await?
            .ok_or_else(|| CoreError::not_found("assistant clarification", id))
    }

    /// Delegations newest first with where they went and why (at most
    /// `limit`, 1..=500), for every company or one.
    pub async fn delegation_history(
        &self,
        company: Option<CompanyId>,
        limit: u32,
    ) -> CoreResult<Vec<DelegationRecord>> {
        self.inner
            .store
            .delegation_history(company, i64::from(limit.clamp(1, 500)))
            .await
    }

    // --- the owner's answers --------------------------------------------

    /// The owner picked `company` for an awaiting clarification: send the
    /// request there. The owner decided, so the pause switch and the hourly
    /// limit do not apply (as for a confirmed proposal); the company must
    /// exist and the owner-only rule is checked again.
    ///
    /// Errors: unknown clarification or company, a clarification that is
    /// no longer awaiting (`Conflict`) or that has no request to send
    /// (`Invalid`: the owner answers it by writing in the conversation).
    pub async fn choose_company(
        &self,
        id: ClarificationId,
        company: CompanyId,
    ) -> CoreResult<Vec<AssistantMessage>> {
        let _turn = self.inner.turn_lock.lock().await;
        let c = self.clarification(id).await?;
        if c.status != ClarificationStatus::Awaiting {
            return Err(CoreError::Conflict(format!(
                "this question was already {}",
                c.status
            )));
        }
        let Some(mut d) = c.pending_action.clone() else {
            return Err(CoreError::Invalid(
                "there is no request waiting on this question; answer it in the conversation"
                    .into(),
            ));
        };
        let chosen = self.inner.org.get_company(company).await?;
        if !self
            .inner
            .store
            .close_clarification(id, ClarificationStatus::Resolved, self.now())
            .await?
        {
            return Err(CoreError::Conflict(
                "this question was answered in the meantime".into(),
            ));
        }
        d.company = chosen.id;
        d.company_name = chosen.name.clone();
        if owner_only(&format!("{}\n{}", d.title, d.detail)) {
            let m = self
                .post(
                    c.conversation_id,
                    NewMessage::assistant(MessageKind::Refusal, action::OWNER_ONLY_MESSAGE),
                )
                .await?;
            return Ok(vec![m]);
        }
        let route = RouteInput::owner(format!(
            "You chose {} when I asked which company should take this.",
            clip(&chosen.name, 120)
        ));
        let (replies, outcome) = self
            .delegate(c.conversation_id, c.request_message_id, &d, route)
            .await?;
        if let TurnAction::Delegated { delegation } = outcome {
            self.inner
                .store
                .set_clarification_delegation(id, delegation)
                .await?;
        }
        Ok(replies)
    }

    /// The owner dismissed an awaiting clarification; nothing is sent.
    pub async fn dismiss_clarification(&self, id: ClarificationId) -> CoreResult<()> {
        let c = self.clarification(id).await?;
        if !self
            .inner
            .store
            .close_clarification(id, ClarificationStatus::Dismissed, self.now())
            .await?
        {
            return Err(CoreError::Conflict(format!(
                "this question was already {}",
                c.status
            )));
        }
        Ok(())
    }
}
