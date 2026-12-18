//! Proposals: delegations held for the owner's OK.

use super::Assistant;
use crate::action::{self, Delegate, clip, owner_only};
use crate::model::*;
use crate::routing::{self, RouteHint, RouteInput};
use crate::store::NewMessage;
use aai_core::{CoreError, CoreResult};

impl Assistant {
    // --- proposals -----------------------------------------------------

    pub(super) async fn propose(
        &self,
        conversation: ConversationId,
        request: AssistantMessageId,
        actions: Vec<(Delegate, Option<RouteHint>)>,
        reason: ProposalReason,
    ) -> CoreResult<(Vec<AssistantMessage>, TurnAction)> {
        let now = self.now();
        let routes: Vec<routing::DelegationRoute> = actions
            .iter()
            .map(|(d, h)| {
                RouteInput::from_hint(h.as_ref(), d).route(
                    conversation,
                    Some(request),
                    d.company,
                    None,
                    now,
                )
            })
            .collect();
        let actions: Vec<Delegate> = actions.into_iter().map(|(d, _)| d).collect();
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
        let m = self
            .inner
            .store
            .insert_proposal_routed(&proposal, &routes, message)
            .await?;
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
        let routes = self.inner.store.proposal_routes(id).await?;
        let mut replies = Vec::new();
        for (i, d) in proposal
            .actions
            .iter()
            .enumerate()
            .take(self.inner.config.max_split)
        {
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
            // The owner made the call; the assistant's reason is kept.
            let route = match routes.iter().find(|r| r.position == i as i64) {
                Some(r) => RouteInput {
                    reason: r.reason.clone(),
                    source: r.reason_source,
                    confidence: r.confidence,
                    decided_by: routing::RouteDecider::Owner,
                },
                None => RouteInput::owner("You confirmed this proposal."),
            };
            let (mut out, _) = self
                .delegate(
                    proposal.conversation_id,
                    proposal.request_message_id,
                    d,
                    route,
                )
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
