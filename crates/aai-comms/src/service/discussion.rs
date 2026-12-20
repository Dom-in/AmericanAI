//! Task discussions: the persistent comment stream attached to a task.
//!
//! Comments outlive the model that wrote them. When an employee's work moves
//! to another model, the replacement reads the same discussion, either in full
//! ([`CommsService::task_discussion`]) or as a budgeted digest for its context
//! window ([`CommsService::task_discussion_digest`]).

use super::{CommsService, count_u64};
use crate::error::CommsResult;
use crate::message::{Message, MessagePage, MessagePayload, NewMessage, Page, short};
use crate::participant::Participant;
use aai_core::id::{CompanyId, EmployeeId, TaskId};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// A discussion rendered for inclusion in an agent's context.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskDigest {
    /// Header line plus one line per included message, oldest first. Empty
    /// when the task has no discussion or the budget cannot fit anything.
    pub text: String,
    pub total_messages: u64,
    /// Messages rendered (always the most recent ones).
    pub included: u64,
    /// Older messages left out to respect the budget.
    pub omitted: u64,
    /// Estimated size of `text`; never exceeds the requested budget.
    pub estimated_tokens: usize,
}

/// Conservative token estimate used for budgeting: one token per four characters, rounded up.
pub fn estimate_tokens(text: &str) -> usize {
    text.chars().count().div_ceil(4)
}

/// Most messages a digest considers; older ones are counted as omitted.
const DIGEST_WINDOW: u32 = 500;

impl CommsService {
    /// Add a comment to the discussion of a task of `company`, creating the
    /// discussion (with its company recorded) on first use. The author joins
    /// the discussion automatically; an employee must belong to `company`.
    /// `payload` decides the message kind; pass [`MessagePayload::Chat`] for
    /// a plain comment.
    pub async fn comment_on_task_in(
        &self,
        task: TaskId,
        company: CompanyId,
        author: Participant,
        body: &str,
        payload: MessagePayload,
    ) -> CommsResult<Message> {
        let channel = self.task_channel_for(task, company).await?;
        self.post(NewMessage::structured(channel.id, author, body, payload).reference_task(task))
            .await
    }

    /// Like [`Self::comment_on_task_in`] for callers without the company at
    /// hand: the task's company is looked up (see [`Self::task_channel`]).
    /// It is never taken from the author, so commenting first cannot claim a
    /// foreign task's discussion for the author's company.
    pub async fn comment_on_task(
        &self,
        task: TaskId,
        author: Participant,
        body: &str,
        payload: MessagePayload,
    ) -> CommsResult<Message> {
        let channel = self.task_channel(task).await?;
        self.post(NewMessage::structured(channel.id, author, body, payload).reference_task(task))
            .await
    }

    /// The whole discussion of a task in posting order. Empty if nobody has commented.
    pub async fn task_discussion(&self, task: TaskId) -> CommsResult<Vec<Message>> {
        let Some(channel) = self.find_task_channel(task).await? else {
            return Ok(Vec::new());
        };
        let sql = format!(
            "{} WHERE m.channel_id = ? AND m.deleted_at IS NULL ORDER BY m.seq ASC",
            super::messages::MESSAGE_SELECT
        );
        let rows = sqlx::query(sqlx::AssertSqlSafe(sql))
            .bind(channel.id.to_string())
            .fetch_all(self.pool())
            .await?;
        rows.iter().map(super::messages::message_from_row).collect()
    }

    /// One page of a task's discussion, for long discussions in the UI.
    pub async fn task_discussion_page(&self, task: TaskId, page: Page) -> CommsResult<MessagePage> {
        match self.find_task_channel(task).await? {
            Some(channel) => {
                self.page_messages("m.channel_id = ?", channel.id.to_string(), page)
                    .await
            }
            None => Ok(MessagePage {
                messages: Vec::new(),
                has_more: false,
            }),
        }
    }

    /// Render the discussion as a compact, chronological text block that fits
    /// `token_budget` (see [`estimate_tokens`]). The most recent messages are
    /// kept; older ones are elided and counted in the header.
    pub async fn task_discussion_digest(
        &self,
        task: TaskId,
        token_budget: usize,
    ) -> CommsResult<TaskDigest> {
        let empty = TaskDigest {
            text: String::new(),
            total_messages: 0,
            included: 0,
            omitted: 0,
            estimated_tokens: 0,
        };
        let Some(channel) = self.find_task_channel(task).await? else {
            return Ok(empty);
        };
        let (total,): (i64,) = sqlx::query_as(
            "SELECT COUNT(*) FROM comms_messages WHERE channel_id = ? AND deleted_at IS NULL",
        )
        .bind(channel.id.to_string())
        .fetch_one(self.pool())
        .await?;
        let total = count_u64(total);
        if total == 0 {
            return Ok(empty);
        }
        let recent = self
            .page_messages(
                "m.channel_id = ?",
                channel.id.to_string(),
                Page::latest(DIGEST_WINDOW),
            )
            .await?
            .messages;

        let mut names: HashMap<EmployeeId, String> = HashMap::new();
        for message in &recent {
            if let Participant::Employee(id) = message.author
                && !names.contains_key(&id)
            {
                let name = self
                    .directory()
                    .display_name(id)
                    .await?
                    .unwrap_or_else(|| format!("employee:{}", short(&id.to_string())));
                names.insert(id, name);
            }
        }
        let lines: Vec<String> = recent.iter().map(|m| digest_line(m, &names)).collect();
        Ok(render_digest(&lines, total, token_budget))
    }
}

/// `[MM-DD HH:MM] Author (kind): content` on a single line.
fn digest_line(message: &Message, names: &HashMap<EmployeeId, String>) -> String {
    let author = match message.author {
        Participant::Owner => "Owner".to_string(),
        Participant::System => "System".to_string(),
        Participant::Person(id) => format!("person:{}", short(&id.to_string())),
        Participant::Employee(id) => names
            .get(&id)
            .cloned()
            .unwrap_or_else(|| format!("employee:{}", short(&id.to_string()))),
    };
    let body = collapse_whitespace(&message.body);
    let content = match message.payload.headline().map(|h| collapse_whitespace(&h)) {
        Some(headline) if headline != body => format!("{headline} -- {body}"),
        _ => body,
    };
    format!(
        "[{}] {author} ({}): {content}",
        message.created_at.format("%m-%d %H:%M"),
        message.kind.as_str()
    )
}

fn collapse_whitespace(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn digest_header(total: u64, included: u64) -> String {
    if included == total {
        format!("Task discussion ({total} messages, oldest first):")
    } else {
        format!(
            "Task discussion ({total} messages; {} earlier omitted, latest {included} shown oldest first):",
            total - included
        )
    }
}

/// Fit the newest of `lines` (oldest first, the tail of a discussion with
/// `total` messages) into the budget. Pure so the budget logic is testable.
pub(crate) fn render_digest(lines: &[String], total: u64, token_budget: usize) -> TaskDigest {
    let budget_chars = token_budget.saturating_mul(4);
    // Reserve room for the longest header this discussion could need (the
    // slack covers the digits of the two counts in the "omitted" form).
    let reserve = digest_header(total, 0)
        .chars()
        .count()
        .max(digest_header(total, total).chars().count())
        + 21;
    let mut remaining = budget_chars.saturating_sub(reserve);
    let mut kept: Vec<String> = Vec::new();
    for line in lines.iter().rev() {
        let cost = line.chars().count() + 1;
        if cost <= remaining {
            remaining -= cost;
            kept.push(line.clone());
            continue;
        }
        // Not even the newest message fits: keep its start rather than nothing.
        if kept.is_empty() && remaining > 24 {
            let cut: String = line.chars().take(remaining - 5).collect();
            kept.push(format!("{cut} ..."));
        }
        break;
    }
    if kept.is_empty() {
        return TaskDigest {
            text: String::new(),
            total_messages: total,
            included: 0,
            omitted: total,
            estimated_tokens: 0,
        };
    }
    kept.reverse();
    let included = kept.len() as u64;
    let mut text = digest_header(total, included);
    for line in &kept {
        text.push('\n');
        text.push_str(line);
    }
    let estimated_tokens = estimate_tokens(&text);
    TaskDigest {
        text,
        total_messages: total,
        included,
        omitted: total - included,
        estimated_tokens,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(n: usize) -> Vec<String> {
        (1..=n)
            .map(|i| format!("[01-01 00:{i:02}] Ada (chat): message number {i}"))
            .collect()
    }

    #[test]
    fn everything_fits_in_a_generous_budget() {
        let d = render_digest(&lines(5), 5, 1000);
        assert_eq!((d.included, d.omitted), (5, 0));
        assert!(
            d.text
                .starts_with("Task discussion (5 messages, oldest first):")
        );
        let body: Vec<&str> = d.text.lines().skip(1).collect();
        assert!(body[0].ends_with("number 1") && body[4].ends_with("number 5"));
    }

    #[test]
    fn tight_budget_keeps_the_newest_and_counts_the_rest() {
        let d = render_digest(&lines(40), 40, 80);
        assert!(d.included > 0 && d.included < 40);
        assert_eq!(d.included + d.omitted, 40);
        assert!(d.estimated_tokens <= 80, "{} tokens", d.estimated_tokens);
        assert!(d.text.lines().last().unwrap().ends_with("number 40"));
        assert!(d.text.contains(&format!("{} earlier omitted", d.omitted)));
    }

    #[test]
    fn budget_is_never_exceeded_at_any_size() {
        let all = lines(30);
        for budget in 0..200 {
            let d = render_digest(&all, 30, budget);
            assert!(
                d.estimated_tokens <= budget,
                "budget {budget} produced {}",
                d.estimated_tokens
            );
            assert_eq!(d.included + d.omitted, 30);
        }
    }

    #[test]
    fn an_oversized_newest_message_is_truncated_not_dropped() {
        let long = vec![format!("[01-01 00:00] Ada (chat): {}", "x".repeat(4000))];
        let d = render_digest(&long, 1, 60);
        assert_eq!(d.included, 1);
        assert!(d.text.ends_with(" ..."));
        assert!(d.estimated_tokens <= 60);
    }

    #[test]
    fn messages_outside_the_window_count_as_omitted() {
        // 3 lines loaded out of a 10-message discussion.
        let d = render_digest(&lines(3), 10, 1000);
        assert_eq!((d.included, d.omitted, d.total_messages), (3, 7, 10));
    }
}
