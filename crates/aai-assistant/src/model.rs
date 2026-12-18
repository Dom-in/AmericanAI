//! Records the assistant keeps: conversations, messages, delegations it is
//! following and proposals waiting for the owner.

use crate::action::{Delegate, StateQuery};
use aai_core::id::{CompanyId, TaskId};
use aai_planner::PlanSessionId;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::fmt;
use std::str::FromStr;

macro_rules! local_id {
    ($($(#[$doc:meta])* $name:ident),* $(,)?) => {$(
        $(#[$doc])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
        #[serde(transparent)]
        pub struct $name(pub uuid::Uuid);

        impl $name {
            /// A fresh, time-ordered id.
            pub fn new() -> Self { Self(uuid::Uuid::now_v7()) }
        }

        impl Default for $name {
            fn default() -> Self { Self::new() }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { self.0.fmt(f) }
        }

        impl FromStr for $name {
            type Err = uuid::Error;
            fn from_str(s: &str) -> Result<Self, Self::Err> { uuid::Uuid::parse_str(s).map(Self) }
        }
    )*};
}

pub(crate) use local_id;

local_id!(
    /// A conversation between the owner and the main assistant.
    ConversationId,
    /// One message in an assistant conversation.
    AssistantMessageId,
    /// A piece of work the assistant sent to a company and follows.
    DelegationId,
    /// Delegations the assistant only proposed, waiting for the owner.
    ProposalId,
);

macro_rules! str_enum {
    ($(#[$doc:meta])* $name:ident { $($variant:ident => $s:literal),* $(,)? }) => {
        $(#[$doc])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
        #[serde(rename_all = "snake_case")]
        pub enum $name { $($variant),* }

        impl $name {
            pub fn as_str(self) -> &'static str {
                match self { $(Self::$variant => $s),* }
            }
        }

        impl FromStr for $name {
            type Err = String;
            fn from_str(s: &str) -> Result<Self, Self::Err> {
                match s {
                    $($s => Ok(Self::$variant),)*
                    other => Err(format!(concat!("unknown ", stringify!($name), " {:?}"), other)),
                }
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { f.write_str(self.as_str()) }
        }
    };
}

pub(crate) use str_enum;

str_enum!(
    /// Who wrote a message.
    Role { Owner => "owner", Assistant => "assistant" }
);

str_enum!(
    /// What an assistant message is, so the UI can present it.
    MessageKind {
        // The owner's own words.
        Owner => "owner",
        // "Sent to <company>: ...": a delegation was made.
        Confirmation => "confirmation",
        // Delegated work finished, failed, needs the owner, or a plan is ready.
        Report => "report",
        // An answer about the state of things, built from the records.
        Answer => "answer",
        // A question back to the owner.
        Clarify => "clarify",
        // Delegations proposed for the owner to confirm.
        Proposal => "proposal",
        // Something the assistant will not do.
        Refusal => "refusal",
        // Rate limits, model unavailable and other notices.
        Notice => "notice",
    }
);

str_enum!(
    /// How the request reached the company.
    DelegationKind {
        // A task for the company's lead.
        Task => "task",
        // A question for the company, answered as a task's completion report.
        Question => "question",
        // A planning objective for the company's CEO.
        Planning => "planning",
    }
);

str_enum!(
    /// Why delegations were proposed rather than carried out.
    ProposalReason {
        // Automatic delegation is paused.
        Paused => "paused",
        // The request was split over several delegations.
        Split => "split",
        // The hourly delegation limit was reached.
        RateLimit => "rate_limit",
    }
);

str_enum!(
    /// How a delegation ended, once the assistant stopped following it.
    DelegationOutcome {
        // The task was completed (or the question answered).
        Completed => "completed",
        // It cannot go on: planning never started or is no longer available.
        Failed => "failed",
        // The task was cancelled.
        Cancelled => "cancelled",
        // The owner rejected the plan.
        Rejected => "rejected",
        // The plan was approved and its project and tasks created.
        Applied => "applied",
        // The task or planning session no longer exists.
        Removed => "removed",
    }
);

str_enum!(
    ProposalStatus { Open => "open", Confirmed => "confirmed", Dismissed => "dismissed" }
);

str_enum!(
    /// What a [`Link`] points at.
    LinkKind {
        Task => "task",
        Project => "project",
        PlanSession => "plan_session",
        Company => "company",
        Proposal => "proposal",
        // A link recorded on a task (file, commit, pull request, URL, run).
        File => "file",
        Commit => "commit",
        PullRequest => "pull_request",
        Url => "url",
        Run => "run",
    }
);

/// Something a message refers to, for the UI to open.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Link {
    pub kind: LinkKind,
    /// An id for app records, the reference itself for task links.
    pub id: String,
    pub label: String,
}

impl Link {
    pub fn new(kind: LinkKind, id: impl ToString, label: impl Into<String>) -> Self {
        Self {
            kind,
            id: id.to_string(),
            label: label.into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Conversation {
    pub id: ConversationId,
    pub title: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssistantMessage {
    pub id: AssistantMessageId,
    pub conversation_id: ConversationId,
    pub role: Role,
    pub kind: MessageKind,
    pub body: String,
    pub links: Vec<Link>,
    /// The company the message is about, if one.
    pub company_id: Option<CompanyId>,
    pub delegation_id: Option<DelegationId>,
    pub proposal_id: Option<ProposalId>,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Delegation {
    pub id: DelegationId,
    pub conversation_id: ConversationId,
    /// The owner message that asked for it.
    pub request_message_id: Option<AssistantMessageId>,
    pub kind: DelegationKind,
    pub company_id: CompanyId,
    /// Task title, the question, or the planning objective.
    pub title: String,
    pub detail: String,
    pub task_id: Option<TaskId>,
    pub plan_session_id: Option<PlanSessionId>,
    /// Dedupe key of the last state reported to the owner.
    pub last_reported: Option<String>,
    /// How it ended, once closed.
    pub outcome: Option<DelegationOutcome>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    /// Set when the assistant stopped following it.
    pub closed_at: Option<DateTime<Utc>>,
}

impl Delegation {
    pub fn is_open(&self) -> bool {
        self.closed_at.is_none()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Proposal {
    pub id: ProposalId,
    pub conversation_id: ConversationId,
    pub request_message_id: Option<AssistantMessageId>,
    pub actions: Vec<Delegate>,
    pub reason: ProposalReason,
    pub status: ProposalStatus,
    pub created_at: DateTime<Utc>,
    pub decided_at: Option<DateTime<Utc>>,
}

/// A delegation as the UI lists it: the record plus where the work stands.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DelegationView {
    #[serde(flatten)]
    pub delegation: Delegation,
    pub company_name: String,
    /// The task's status word (`in_progress`, ...) or the planning session's
    /// (`awaiting_approval`, ...); `None` while planning is starting or when
    /// the record is gone.
    pub status: Option<String>,
    /// Plain language: "Grace is working on it", "plan ready for your approval".
    pub status_detail: String,
}

/// What one owner message led to.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TurnOutcome {
    pub owner_message: AssistantMessage,
    pub replies: Vec<AssistantMessage>,
    /// What the assistant did, for logs and the UI.
    pub action: TurnAction,
    /// The model that interpreted the request, when one was reached.
    pub model_id: Option<String>,
}

/// What the assistant did with an owner message.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum TurnAction {
    Delegated {
        delegation: DelegationId,
    },
    Proposed {
        proposal: ProposalId,
        reason: ProposalReason,
    },
    Answered {
        query: StateQuery,
    },
    Clarified,
    Refused,
    /// The model could not be reached or gave no usable answer.
    Failed,
}

/// The "Today" panel: what needs the owner, what runs, what got done.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Today {
    pub needs_you: Vec<TodayItem>,
    pub in_progress: Vec<TodayItem>,
    pub done_today: Vec<TodayItem>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TodayItem {
    /// `task`, `plan_session` or `proposal`.
    pub kind: LinkKind,
    pub id: String,
    pub company_id: Option<CompanyId>,
    pub company_name: String,
    pub title: String,
    /// Plain-language state: "waiting for your OK", "failed: ...", "Ada is on it".
    pub detail: String,
    /// The record's status word (`in_progress`, `awaiting_approval`, ...).
    pub status: String,
}
