//! What needs the owner, ranked by the rule on [`Urgency`].
//!
//! Severity per kind (0 none to 3 critical):
//!
//! | Kind | Severity |
//! |------|----------|
//! | Tool approval | its recorded risk: low 0, medium 1, high 2, critical 3 |
//! | Inbox message | escalation 3; approval or review request 2; other 1 |
//! | Notification | its recorded severity (0 info to 3 critical) |
//! | Held automation step, question, plan decision, failed or blocked run or task | 2 |
//! | Review, assistant proposal, starved or stalled run | 1 |

use crate::error::{DigestError, DigestResult};
use crate::model::{AttentionItem, AttentionKind, LinkTarget, Screen, Urgency};
use crate::rows::{headline, named, opt_text, text, time};
use crate::{AttentionOptions, DigestReader, sql};
use aai_storage::sqlx::{self, sqlite::SqliteRow};
use chrono::{DateTime, Utc};

const TITLE_CHARS: usize = 140;

/// Which source a row came from; decides kind, urgency, severity and link.
#[derive(Debug, Clone, Copy)]
enum Source {
    Approval,
    Automation,
    Question,
    Plan,
    Proposal,
    Inbox,
    Task,
    Run,
    Notification,
}

impl DigestReader {
    /// Everything waiting on `owner` (a comms participant key, normally
    /// [`crate::OWNER`]) at `now`, most urgent first, at most
    /// `opts.max_items` items.
    pub async fn needs_attention(
        &self,
        owner: &str,
        now: DateTime<Utc>,
        opts: &AttentionOptions,
    ) -> DigestResult<Vec<AttentionItem>> {
        let limit = i64::from(opts.per_kind_limit);
        let failed_since = aai_storage::ts(now - opts.failure_window);
        let stalled_before = aai_storage::ts(now - opts.stall_after);
        let pool = self.pool();
        let mut items = Vec::new();

        let simple = [
            (sql::ATTN_APPROVALS, Source::Approval),
            (sql::ATTN_AUTOMATIONS, Source::Automation),
            (sql::ATTN_QUESTIONS, Source::Question),
            (sql::ATTN_PLANS, Source::Plan),
            (sql::ATTN_PROPOSALS, Source::Proposal),
            (sql::ATTN_NOTIFICATIONS, Source::Notification),
            (sql::ATTN_RUNS_STUCK, Source::Run),
        ];
        for (statement, source) in simple {
            let rows = sqlx::query(statement).bind(limit).fetch_all(pool).await?;
            push_rows(&mut items, &rows, source)?;
        }

        let rows = sqlx::query(sql::ATTN_INBOX)
            .bind(owner)
            .bind(limit)
            .fetch_all(pool)
            .await?;
        push_rows(&mut items, &rows, Source::Inbox)?;

        for status in ["reviewing", "blocked", "failed"] {
            let rows = sqlx::query(sql::ATTN_TASKS)
                .bind(status)
                .bind(limit)
                .fetch_all(pool)
                .await?;
            push_rows(&mut items, &rows, Source::Task)?;
        }

        for (statement, at) in [
            (sql::ATTN_RUNS_FAILED, &failed_since),
            (sql::ATTN_RUNS_STALLED, &stalled_before),
        ] {
            let rows = sqlx::query(statement)
                .bind(at)
                .bind(limit)
                .fetch_all(pool)
                .await?;
            push_rows(&mut items, &rows, Source::Run)?;
        }

        rank(&mut items);
        items.truncate(opts.max_items);
        Ok(items)
    }
}

/// Sort by the documented rule: urgency, severity (high first), waiting
/// longest first, id.
pub(crate) fn rank(items: &mut [AttentionItem]) {
    items.sort_by(|a, b| {
        a.urgency
            .cmp(&b.urgency)
            .then(b.severity.cmp(&a.severity))
            .then(a.since.cmp(&b.since))
            .then(a.link.id.cmp(&b.link.id))
    });
}

fn push_rows(out: &mut Vec<AttentionItem>, rows: &[SqliteRow], source: Source) -> DigestResult<()> {
    for row in rows {
        out.push(item(row, source)?);
    }
    Ok(())
}

fn item(row: &SqliteRow, source: Source) -> DigestResult<AttentionItem> {
    let id = text(row, "id")?;
    let tag = opt_text(row, "tag")?.unwrap_or_default();
    let link_id = opt_text(row, "link_id")?;
    let raw_title = opt_text(row, "title")?.unwrap_or_default();
    let mut detail = opt_text(row, "detail")?.filter(|d| !d.trim().is_empty());

    let (kind, urgency, severity, link) = match source {
        Source::Approval => (
            AttentionKind::ToolApproval,
            Urgency::Decide,
            risk_severity(&tag)?,
            LinkTarget::new(Screen::Reviews, id.clone()),
        ),
        Source::Automation => (
            AttentionKind::AutomationApproval,
            Urgency::Decide,
            2,
            LinkTarget::new(Screen::Automations, id.clone()),
        ),
        Source::Question => (
            AttentionKind::Question,
            Urgency::Decide,
            2,
            LinkTarget::new(Screen::Questions, id.clone()),
        ),
        Source::Plan => {
            detail = Some(match tag.as_str() {
                "needs_answers" => "The plan has questions for you".to_string(),
                _ => "The plan is waiting for your approval".to_string(),
            });
            (
                AttentionKind::PlanDecision,
                Urgency::Decide,
                2,
                LinkTarget::new(Screen::Planning, id.clone()),
            )
        }
        Source::Proposal => {
            detail = Some(match tag.as_str() {
                "paused" => "Automatic delegation is paused; confirm to send it".to_string(),
                "split" => "It would go to several companies; confirm to send it".to_string(),
                "rate_limit" => {
                    "The hourly delegation limit was reached; confirm to send it".to_string()
                }
                other => other.to_string(),
            });
            (
                AttentionKind::AssistantProposal,
                Urgency::Message,
                1,
                LinkTarget::new(Screen::Assistant, required(link_id, "conversation")?),
            )
        }
        Source::Inbox => {
            let (urgency, severity) = match tag.as_str() {
                "escalation" => (Urgency::Decide, 3),
                "approval_request" | "review_request" => (Urgency::Decide, 2),
                _ => (Urgency::Message, 1),
            };
            let reason = tag.replace('_', " ");
            detail = Some(match detail {
                Some(channel) => format!("{reason} in {channel}"),
                None => reason,
            });
            (
                AttentionKind::InboxMessage,
                urgency,
                severity,
                LinkTarget::new(Screen::Channel, required(link_id, "channel")?),
            )
        }
        Source::Task => {
            let (kind, urgency, severity) = match tag.as_str() {
                "reviewing" => (AttentionKind::Review, Urgency::Review, 1),
                "blocked" => (AttentionKind::TaskBlocked, Urgency::Broken, 2),
                "failed" => (AttentionKind::TaskFailed, Urgency::Broken, 2),
                other => return Err(unexpected("task status", other)),
            };
            let link = if kind == AttentionKind::Review {
                LinkTarget::new(Screen::Reviews, id.clone())
            } else {
                LinkTarget::new(Screen::Task, id.clone())
            };
            (kind, urgency, severity, link)
        }
        Source::Run => {
            let (kind, severity) = match tag.as_str() {
                "failed" => (AttentionKind::RunFailed, 2),
                "blocked" => (AttentionKind::RunBlocked, 2),
                "waiting_for_resources" => (AttentionKind::RunWaitingForResources, 1),
                _ => (AttentionKind::RunStalled, 1),
            };
            (
                kind,
                Urgency::Broken,
                severity,
                LinkTarget::new(Screen::Run, id.clone()),
            )
        }
        Source::Notification => {
            let severity = tag
                .parse::<u8>()
                .ok()
                .filter(|s| *s <= 3)
                .ok_or_else(|| unexpected("notification severity", &tag))?;
            let urgency = if severity >= 3 {
                Urgency::Broken
            } else {
                Urgency::Info
            };
            let link = match link_id {
                Some(task) => LinkTarget::new(Screen::Task, task),
                None => LinkTarget::new(Screen::Notifications, id.clone()),
            };
            (AttentionKind::Notification, urgency, severity, link)
        }
    };

    let title = match headline(&raw_title, TITLE_CHARS) {
        t if !t.is_empty() => t,
        _ => fallback_title(kind).to_string(),
    };
    Ok(AttentionItem {
        kind,
        urgency,
        severity,
        company: named(row, "company_id", "company_name")?,
        employee: named(row, "employee_id", "employee_name")?,
        title,
        detail: detail.map(|d| headline(&d, TITLE_CHARS)),
        since: time(row, "since")?,
        link,
    })
}

fn risk_severity(risk: &str) -> DigestResult<u8> {
    Ok(match risk {
        "low" => 0,
        "medium" => 1,
        "high" => 2,
        "critical" => 3,
        other => return Err(unexpected("approval risk", other)),
    })
}

fn required(v: Option<String>, what: &str) -> DigestResult<String> {
    v.ok_or_else(|| DigestError::Corrupt(format!("attention row without its {what} id")))
}

fn unexpected(what: &str, value: &str) -> DigestError {
    DigestError::Corrupt(format!("unexpected {what} {value:?}"))
}

/// Shown only when the recorded title is empty.
fn fallback_title(kind: AttentionKind) -> &'static str {
    match kind {
        AttentionKind::ToolApproval => "A tool call is waiting for approval",
        AttentionKind::AutomationApproval => "An automation is waiting for your answer",
        AttentionKind::Question => "An employee has a question for you",
        AttentionKind::PlanDecision => "A plan is waiting for you",
        AttentionKind::AssistantProposal => "The assistant proposed work",
        AttentionKind::InboxMessage => "A message for you",
        AttentionKind::Review => "Work is waiting for review",
        AttentionKind::RunFailed => "A run failed",
        AttentionKind::RunBlocked => "A run is blocked",
        AttentionKind::RunWaitingForResources => "A run has no usable model",
        AttentionKind::RunStalled => "A run has stopped reporting progress",
        AttentionKind::TaskBlocked => "A task is blocked",
        AttentionKind::TaskFailed => "A task failed",
        AttentionKind::Notification => "Notification",
    }
}
