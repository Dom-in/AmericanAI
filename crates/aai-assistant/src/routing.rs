//! Why each handoff went where it went, and the questions the assistant asks
//! the owner instead of guessing.
//!
//! Every delegation carries a [`DelegationRoute`]: the company, the employee
//! who got the work, a short reason, who gave that reason and how sure the
//! assistant was. The model may say how sure it is (`confidence: "low"`);
//! when it is unsure, or the company it named is unknown or ambiguous, the
//! assistant records a [`Clarification`] and asks the owner rather than
//! picking a company itself.
//!
//! A reason written by a model is untrusted text: it is stored as written
//! (clipped), shown to the owner as the model's words, and fenced with
//! [`fence_reason`] whenever it is shown back to a model.

use crate::action::{self, CompanyMatch, CompanyRef, Decision, Delegate, Interpretation, clip};
use crate::model::{
    AssistantMessageId, ConversationId, Delegation, DelegationId, ProposalId, local_id, str_enum,
};
use crate::prompt::defuse;
use aai_core::id::{CompanyId, EmployeeId};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fmt;
use std::str::FromStr;

local_id!(
    /// One routing record.
    RouteId,
    /// A question the assistant asked the owner instead of guessing.
    ClarificationId,
);

str_enum!(
    /// How sure the assistant was about where the work should go.
    RouteConfidence { High => "high", Low => "low", Unstated => "unstated" }
);

str_enum!(
    /// Who wrote a reason. `Model` reasons are untrusted text.
    ReasonSource { Model => "model", Owner => "owner", System => "system" }
);

str_enum!(
    /// Who made the final call on where the work went.
    RouteDecider { Assistant => "assistant", Owner => "owner" }
);

str_enum!(
    /// What a clarification asks.
    ClarificationTopic { WhichCompany => "which_company", WhatIsWanted => "what_is_wanted" }
);

str_enum!(
    /// Where a clarification stands.
    ClarificationStatus {
        // Waiting for the owner.
        Awaiting => "awaiting",
        // The owner wrote again in the conversation.
        Answered => "answered",
        // The owner picked a company and the request was sent there.
        Resolved => "resolved",
        // The owner dismissed it.
        Dismissed => "dismissed",
    }
);

/// The longest reason kept, in characters.
pub const MAX_REASON: usize = 300;

/// The tag a reason is fenced in when shown back to a model.
pub const REASON_TAG: &str = "untrusted_reason";

/// `text` fenced as untrusted data for a model: every tag opener inside is
/// defused, so the text cannot close the fence or open another one.
pub fn fence_reason(text: &str) -> String {
    format!("<{REASON_TAG}>{}</{REASON_TAG}>", defuse(text))
}

/// Why one delegation went where it went.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DelegationRoute {
    pub id: RouteId,
    pub conversation_id: ConversationId,
    pub request_message_id: Option<AssistantMessageId>,
    /// Set for delegations that were made.
    pub delegation_id: Option<DelegationId>,
    /// Set for delegations still waiting in a proposal.
    pub proposal_id: Option<ProposalId>,
    /// Position inside the proposal (0 for delegations).
    pub position: i64,
    pub company_id: CompanyId,
    /// The employee who got the work; `None` for planning and when nobody
    /// leads the company.
    pub employee_id: Option<EmployeeId>,
    /// Untrusted when `reason_source` is `model`.
    pub reason: String,
    pub reason_source: ReasonSource,
    pub confidence: RouteConfidence,
    pub decided_by: RouteDecider,
    pub created_at: DateTime<Utc>,
}

impl DelegationRoute {
    /// The reason as it may be shown to a model: always fenced.
    pub fn reason_for_model(&self) -> String {
        fence_reason(&self.reason)
    }
}

/// A company the owner may pick in answer to a clarification.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompanyChoice {
    pub id: CompanyId,
    pub name: String,
}

impl From<&CompanyRef> for CompanyChoice {
    fn from(c: &CompanyRef) -> Self {
        Self {
            id: c.id,
            name: c.name.clone(),
        }
    }
}

/// A question asked of the owner instead of guessing.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Clarification {
    pub id: ClarificationId,
    pub conversation_id: ConversationId,
    pub request_message_id: Option<AssistantMessageId>,
    /// The clarify message in the conversation.
    pub message_id: Option<AssistantMessageId>,
    pub topic: ClarificationTopic,
    pub question: String,
    /// Companies the owner may pick from (may be empty).
    pub candidates: Vec<CompanyChoice>,
    /// The company the assistant leaned towards, if any.
    pub suggested_company_id: Option<CompanyId>,
    /// The model's reason for its suggestion: untrusted text.
    pub reason: Option<String>,
    /// The request, ready to send to whichever company the owner picks.
    pub pending_action: Option<Delegate>,
    pub status: ClarificationStatus,
    pub answer_message_id: Option<AssistantMessageId>,
    pub delegation_id: Option<DelegationId>,
    pub created_at: DateTime<Utc>,
    pub resolved_at: Option<DateTime<Utc>>,
}

impl Clarification {
    /// Whether the owner can answer it by picking a company.
    pub fn can_pick_company(&self) -> bool {
        self.status == ClarificationStatus::Awaiting && self.pending_action.is_some()
    }
}

/// A delegation with where it went and why, for the history list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DelegationRecord {
    #[serde(flatten)]
    pub delegation: Delegation,
    pub company_name: String,
    pub employee_id: Option<EmployeeId>,
    pub employee_name: Option<String>,
    /// `None` for delegations made before reasons were recorded.
    pub route: Option<DelegationRoute>,
}

/// The routing part of a delegation about to be made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RouteInput {
    pub reason: String,
    pub source: ReasonSource,
    pub confidence: RouteConfidence,
    pub decided_by: RouteDecider,
}

impl RouteInput {
    /// The owner made the call (confirmed, or picked the company).
    pub fn owner(reason: impl Into<String>) -> Self {
        Self {
            reason: reason.into(),
            source: ReasonSource::Owner,
            confidence: RouteConfidence::High,
            decided_by: RouteDecider::Owner,
        }
    }

    /// The assistant's own call, from what the model said about it.
    pub fn from_hint(hint: Option<&RouteHint>, d: &Delegate) -> Self {
        match hint.and_then(|h| h.reason.clone().map(|r| (r, h.confidence))) {
            Some((reason, confidence)) => Self {
                reason,
                source: ReasonSource::Model,
                confidence,
                decided_by: RouteDecider::Assistant,
            },
            None => Self {
                reason: format!(
                    "The model gave no reason; it named {}, which matches one of your companies.",
                    clip(&d.company_name, 120)
                ),
                source: ReasonSource::System,
                confidence: hint.map_or(RouteConfidence::Unstated, |h| h.confidence),
                decided_by: RouteDecider::Assistant,
            },
        }
    }

    pub fn route(
        &self,
        conversation: ConversationId,
        request: Option<AssistantMessageId>,
        company: CompanyId,
        employee: Option<EmployeeId>,
        at: DateTime<Utc>,
    ) -> DelegationRoute {
        DelegationRoute {
            id: RouteId::new(),
            conversation_id: conversation,
            request_message_id: request,
            delegation_id: None,
            proposal_id: None,
            position: 0,
            company_id: company,
            employee_id: employee,
            reason: self.reason.clone(),
            reason_source: self.source,
            confidence: self.confidence,
            decided_by: self.decided_by,
            created_at: at,
        }
    }
}

/// What one model call said about routing, beside its decision.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct RouteHint {
    pub reason: Option<String>,
    pub confidence: RouteConfidence,
    /// For `clarify`: what it asks; for delegations, set when the company
    /// was unknown or ambiguous.
    pub topic: Option<ClarificationTopic>,
    /// Companies to offer the owner.
    pub candidates: Vec<CompanyRef>,
    /// For delegations to an unknown or ambiguous company: the request,
    /// validated against the first candidate, to send once the owner picks.
    pub pending: Option<Delegate>,
}

// `str_enum!` cannot mark a `#[default]` variant, so this cannot be derived.
#[allow(clippy::derivable_impls)]
impl Default for RouteConfidence {
    fn default() -> Self {
        Self::Unstated
    }
}

const DELEGATING_TOOLS: [&str; 3] = [
    action::DELEGATE_TASK,
    action::ASK_COMPANY,
    action::START_PLANNING,
];

/// Read the routing fields of one model call: `reason` and `confidence` on
/// the delegating tools, `topic` and `companies` on `clarify`. Never fails:
/// missing or odd values mean no reason and unstated confidence.
pub(crate) fn hint(
    name: &str,
    args: &Value,
    companies: &[CompanyRef],
    owner_text: &str,
) -> RouteHint {
    let reason = args
        .get("reason")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|r| !r.is_empty())
        .map(|r| clip(r, MAX_REASON));
    let confidence = match args.get("confidence").and_then(Value::as_str) {
        Some("high") => RouteConfidence::High,
        Some("low") => RouteConfidence::Low,
        _ => RouteConfidence::Unstated,
    };
    let mut h = RouteHint {
        reason,
        confidence,
        ..RouteHint::default()
    };
    if name == action::CLARIFY {
        let which = args.get("topic").and_then(Value::as_str) == Some("which_company");
        h.topic = Some(if which {
            ClarificationTopic::WhichCompany
        } else {
            ClarificationTopic::WhatIsWanted
        });
        let named: Vec<&str> = args
            .get("companies")
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(Value::as_str).collect())
            .unwrap_or_default();
        for n in named {
            if let CompanyMatch::One(c) = action::resolve_company(n, companies)
                && !h.candidates.contains(&c)
            {
                h.candidates.push(c);
            }
        }
        if which && h.candidates.is_empty() {
            h.candidates = companies.to_vec();
        }
    } else if DELEGATING_TOOLS.contains(&name) {
        let given = args.get("company").and_then(Value::as_str).unwrap_or("");
        let candidates = match action::resolve_company(given, companies) {
            CompanyMatch::One(_) => Vec::new(),
            CompanyMatch::Ambiguous(v) => v,
            CompanyMatch::Unknown => companies.to_vec(),
        };
        if !candidates.is_empty() {
            h.topic = Some(ClarificationTopic::WhichCompany);
            h.pending = pending_for(name, args, &candidates[0], companies, owner_text);
            h.candidates = candidates;
        }
    }
    h
}

/// The request validated as if it named `company`, so it can be sent once
/// the owner picks one. `None` when it would not validate (or is refused).
fn pending_for(
    name: &str,
    args: &Value,
    company: &CompanyRef,
    companies: &[CompanyRef],
    owner_text: &str,
) -> Option<Delegate> {
    let mut args = args.clone();
    args.as_object_mut()?
        .insert("company".into(), Value::String(company.name.clone()));
    match action::interpret(name, &args, companies, owner_text) {
        Interpretation::Decided(Decision::Delegate(d)) => Some(d),
        _ => None,
    }
}

/// "A, B or C".
pub(crate) fn either(names: &[CompanyChoice]) -> String {
    let names: Vec<&str> = names.iter().map(|c| c.name.as_str()).collect();
    match names.as_slice() {
        [] => String::new(),
        [one] => (*one).to_string(),
        [init @ .., last] => format!("{} or {last}", init.join(", ")),
    }
}

/// The question asked when the model was unsure about the company.
pub(crate) fn unsure_question(d: &Delegate, reason: Option<&str>, all: &[CompanyChoice]) -> String {
    let why = reason
        .map(|r| format!(" (the model's reasoning: \u{201c}{}\u{201d})", clip(r, 200)))
        .unwrap_or_default();
    format!(
        "I'm not sure {} is the right company for this{why}, so I haven't sent it. Which company should take it: {}?",
        d.company_name,
        either(all)
    )
}
