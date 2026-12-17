//! Channel summaries.
//!
//! The application plugs a model in by implementing [`Summariser`]. The
//! default, [`StructuredSummariser`], needs no model: it reads the typed
//! payloads of structured messages and reports counts, decisions, blockers,
//! completions and open questions deterministically.

use crate::channel::Channel;
use crate::error::CommsResult;
use crate::message::{Message, MessageKind, MessagePayload};
use aai_core::id::{ChannelId, MessageId};
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[async_trait]
pub trait Summariser: Send + Sync {
    /// Recorded with each stored summary so readers know what produced it.
    fn name(&self) -> &str;

    /// Summarise `messages` (oldest first, never empty) from `channel`.
    /// Report failures as [`crate::CommsError::Summariser`].
    async fn summarise(&self, channel: &Channel, messages: &[Message]) -> CommsResult<String>;
}

/// A stored summary and the contiguous range of messages it covers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChannelSummary {
    pub id: i64,
    pub channel_id: ChannelId,
    pub from_message_id: MessageId,
    pub to_message_id: MessageId,
    /// Ordering positions of the first and last covered message (inclusive).
    pub from_seq: i64,
    pub to_seq: i64,
    pub message_count: u32,
    pub generator: String,
    pub summary: String,
    pub created_at: DateTime<Utc>,
}

/// Deterministic, model-free summariser.
#[derive(Debug, Clone, Copy, Default)]
pub struct StructuredSummariser;

impl StructuredSummariser {
    pub const NAME: &'static str = "structured";

    /// The summary text. Pure: same messages, same output.
    pub fn render(messages: &[Message]) -> String {
        let mut counts: BTreeMap<MessageKind, usize> = BTreeMap::new();
        let mut authors: Vec<String> = Vec::new();
        for m in messages {
            *counts.entry(m.kind).or_default() += 1;
            let key = m.author.key();
            if !authors.contains(&key) {
                authors.push(key);
            }
        }
        let by_kind = counts
            .iter()
            .map(|(k, n)| format!("{} {n}", k.as_str()))
            .collect::<Vec<_>>()
            .join(", ");
        let mut out = format!(
            "{} messages from {} participants ({by_kind}).",
            messages.len(),
            authors.len()
        );

        let mut section = |title: &str, items: Vec<String>| {
            if !items.is_empty() {
                out.push_str(&format!("\n{title}:"));
                for item in items {
                    out.push_str(&format!("\n- {item}"));
                }
            }
        };
        let pick = |f: &dyn Fn(&MessagePayload) -> Option<String>| {
            messages
                .iter()
                .filter_map(|m| f(&m.payload))
                .collect::<Vec<_>>()
        };

        section(
            "Decisions",
            pick(&|p| match p {
                MessagePayload::ApprovalDecision(_) | MessagePayload::ReviewResult(_) => {
                    p.headline()
                }
                _ => None,
            }),
        );
        section(
            "Blockers",
            pick(&|p| {
                matches!(p, MessagePayload::Blocker(_))
                    .then(|| p.headline())
                    .flatten()
            }),
        );
        section(
            "Escalations",
            pick(&|p| {
                matches!(p, MessagePayload::Escalation(_))
                    .then(|| p.headline())
                    .flatten()
            }),
        );
        section(
            "Completions",
            pick(&|p| {
                matches!(p, MessagePayload::CompletionReport(_))
                    .then(|| p.headline())
                    .flatten()
            }),
        );
        section(
            "Pending requests",
            pick(&|p| match p {
                MessagePayload::ApprovalRequest(_) | MessagePayload::ReviewRequest(_) => {
                    p.headline()
                }
                _ => None,
            }),
        );
        section(
            "Questions",
            pick(&|p| {
                matches!(p, MessagePayload::Question(_))
                    .then(|| p.headline())
                    .flatten()
            }),
        );
        section(
            "Model handovers",
            pick(&|p| {
                matches!(p, MessagePayload::HandoverNotice(_))
                    .then(|| p.headline())
                    .flatten()
            }),
        );
        out
    }
}

#[async_trait]
impl Summariser for StructuredSummariser {
    fn name(&self) -> &str {
        Self::NAME
    }

    async fn summarise(&self, _channel: &Channel, messages: &[Message]) -> CommsResult<String> {
        Ok(Self::render(messages))
    }
}
