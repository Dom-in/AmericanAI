//! Plain data: channel kinds, status, notices, decisions, audit events.

use aai_core::RiskLevel;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// Which owner channel. Telegram for approvals; the AmericanAI phone app
/// later plugs in as another kind with the same security rules. Discord is a
/// chat with the employees ([`crate::discord`]) and decides approvals only
/// for the one account the owner chose for them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChannelKind {
    Telegram,
    PhoneApp,
    Discord,
}

impl ChannelKind {
    pub fn as_str(self) -> &'static str {
        match self {
            ChannelKind::Telegram => "telegram",
            ChannelKind::PhoneApp => "phone_app",
            ChannelKind::Discord => "discord",
        }
    }
    pub fn display_name(self) -> &'static str {
        match self {
            ChannelKind::Telegram => "Telegram",
            ChannelKind::PhoneApp => "AmericanAI phone app",
            ChannelKind::Discord => "Discord",
        }
    }
    /// Keyring entry name for the channel credential. The DB stores only this name.
    pub fn secret_ref(self) -> &'static str {
        match self {
            ChannelKind::Telegram => "ownerlink.telegram.bot_token",
            ChannelKind::PhoneApp => "ownerlink.phone_app.device_key",
            ChannelKind::Discord => "ownerlink.discord.bot_token",
        }
    }
}

/// What the Integrations list shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IntegrationStatus {
    /// Off (the default), or enabled but not yet paired.
    NotSetUp,
    Paired,
    Paused,
    Error,
}

impl IntegrationStatus {
    pub fn label(self) -> &'static str {
        match self {
            IntegrationStatus::NotSetUp => "Not set up",
            IntegrationStatus::Paired => "Paired",
            IntegrationStatus::Paused => "Paused",
            IntegrationStatus::Error => "Error",
        }
    }
}

/// Status of one channel, for the desk UI. Never contains a credential or a raw chat id.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct StatusView {
    pub channel: ChannelKind,
    pub name: &'static str,
    pub description: &'static str,
    pub status: IntegrationStatus,
    pub status_label: &'static str,
    pub enabled: bool,
    pub paired: bool,
    pub paused: bool,
    pub pairing_active: bool,
    pub pairing_expires_at: Option<DateTime<Utc>>,
    /// Set when the last pairing code was burnt by too many wrong codes, so
    /// the desk can tell the owner to start pairing again.
    pub pairing_burnt_at: Option<DateTime<Utc>>,
    pub paired_at: Option<DateTime<Utc>>,
    /// First 12 hex chars of the salted sender digest, to tell pairings apart.
    pub sender_fingerprint: Option<String>,
    pub last_error: Option<String>,
    pub queued_messages: i64,
}

/// A one-time pairing code to show at the desk.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PairingCode {
    pub code: String,
    pub expires_at: DateTime<Utc>,
}

/// A held action waiting for a human, as shown on the phone.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ApprovalNotice {
    /// Id in the domain store (e.g. the `ApprovalId`).
    pub approval_id: String,
    /// `HeldAction::kind`, e.g. `tool_call`.
    pub approval_kind: String,
    pub title: String,
    pub employee: String,
    /// The exact command or action summary.
    pub action_summary: String,
    pub risk: RiskLevel,
    /// Deletes, force-pushes, publishing, spending: never approved off-desk.
    pub destructive: bool,
}

/// Something to tell the owner.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Notice {
    Approval(ApprovalNotice),
    /// An approval the owner was told about before and that still waits.
    Reminder {
        approval: ApprovalNotice,
        waited_hours: i64,
    },
    TaskFinished {
        title: String,
        employee: String,
        succeeded: bool,
        summary: String,
    },
    Budget {
        title: String,
        detail: String,
    },
    Test,
}

impl Notice {
    pub fn kind(&self) -> &'static str {
        match self {
            Notice::Approval(_) => "approval",
            Notice::Reminder { .. } => "reminder",
            Notice::TaskFinished { .. } => "task",
            Notice::Budget { .. } => "budget",
            Notice::Test => "test",
        }
    }
}

/// The one rule for what a phone may approve: never Critical, never destructive.
/// Denying is always allowed: refusing is the safe direction.
pub fn phone_may_approve(risk: RiskLevel, destructive: bool) -> bool {
    !destructive && !matches!(risk, RiskLevel::Critical)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PhoneVerdict {
    /// "Allow once": approves this one held action, grants nothing standing.
    AllowOnce,
    Deny,
}

impl PhoneVerdict {
    pub fn as_str(self) -> &'static str {
        match self {
            PhoneVerdict::AllowOnce => "approve",
            PhoneVerdict::Deny => "deny",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "approve" => Some(PhoneVerdict::AllowOnce),
            "deny" => Some(PhoneVerdict::Deny),
            _ => None,
        }
    }
}

/// A verified button press from the paired sender, handed to the app.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ChannelDecision {
    pub channel: ChannelKind,
    pub approval_id: String,
    pub approval_kind: String,
    pub verdict: PhoneVerdict,
    /// Salted digest of the sender (never the raw chat id).
    pub sender_hash: String,
    pub decided_at: DateTime<Utc>,
}

/// "/stop" from the paired sender.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct StopRequest {
    pub channel: ChannelKind,
    pub sender_hash: String,
    pub at: DateTime<Utc>,
}

/// One thing that happened on the link. Written to `owner_link_events` and
/// handed to the app's [`crate::AuditSink`].
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct LinkEvent {
    pub channel: ChannelKind,
    /// e.g. `ownerlink.paired`, `ownerlink.rejected_sender`, `ownerlink.decision`.
    pub kind: &'static str,
    pub sender_hash: Option<String>,
    pub approval_id: Option<String>,
    pub detail: String,
    pub at: DateTime<Utc>,
}
