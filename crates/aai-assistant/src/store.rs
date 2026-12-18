//! SQLite persistence (migration 0030). Rows in, records out; no rules.

use crate::model::*;
use aai_core::id::{CompanyId, TaskId};
use aai_core::{CoreError, CoreResult};
use aai_planner::PlanSessionId;
use aai_storage::{parse_ts, ts};
use chrono::{DateTime, Utc};
use sqlx::sqlite::SqliteRow;
use sqlx::{Row, SqlitePool};
use std::str::FromStr;

pub(crate) fn db_err(e: sqlx::Error) -> CoreError {
    CoreError::Storage(e.to_string())
}

fn corrupt(what: &str, e: impl std::fmt::Display) -> CoreError {
    CoreError::Internal(format!("stored {what} is unreadable: {e}"))
}

fn parse<T: FromStr>(what: &str, s: &str) -> CoreResult<T>
where
    T::Err: std::fmt::Display,
{
    T::from_str(s).map_err(|e| corrupt(what, e))
}

fn parse_opt<T: FromStr>(what: &str, s: Option<String>) -> CoreResult<Option<T>>
where
    T::Err: std::fmt::Display,
{
    s.map(|s| parse(what, &s)).transpose()
}

fn time(s: &str) -> CoreResult<DateTime<Utc>> {
    parse_ts(s).map_err(|e| corrupt("timestamp", e))
}

fn time_opt(s: Option<String>) -> CoreResult<Option<DateTime<Utc>>> {
    s.map(|s| time(&s)).transpose()
}

/// A message about to be written.
#[derive(Debug, Clone)]
pub(crate) struct NewMessage {
    pub role: Role,
    pub kind: MessageKind,
    pub body: String,
    pub links: Vec<Link>,
    pub company_id: Option<CompanyId>,
    pub delegation_id: Option<DelegationId>,
    pub proposal_id: Option<ProposalId>,
}

impl NewMessage {
    pub fn assistant(kind: MessageKind, body: impl Into<String>) -> Self {
        Self {
            role: Role::Assistant,
            kind,
            body: body.into(),
            links: Vec::new(),
            company_id: None,
            delegation_id: None,
            proposal_id: None,
        }
    }

    pub fn links(mut self, links: Vec<Link>) -> Self {
        self.links = links;
        self
    }

    pub fn company(mut self, company: CompanyId) -> Self {
        self.company_id = Some(company);
        self
    }

    pub fn delegation(mut self, d: DelegationId) -> Self {
        self.delegation_id = Some(d);
        self
    }

    pub fn proposal(mut self, p: ProposalId) -> Self {
        self.proposal_id = Some(p);
        self
    }
}

/// How a report changes its delegation.
pub(crate) struct ReportUpdate<'a> {
    pub delegation: DelegationId,
    /// Dedupe key: the report is written only if this differs from the last one.
    pub key: &'a str,
    /// Close the delegation with this outcome.
    pub close: Option<DelegationOutcome>,
}

#[derive(Clone)]
pub(crate) struct Store {
    pool: SqlitePool,
}

macro_rules! message_columns { () => { "id, conversation_id, role, kind, body, links, company_id, delegation_id, proposal_id, created_at" }; }
macro_rules! delegation_columns { () => { "id, conversation_id, request_message_id, kind, company_id, title, detail, task_id, plan_session_id, last_reported, outcome, created_at, updated_at, closed_at" }; }
macro_rules! proposal_columns {
    () => {
        "id, conversation_id, request_message_id, actions, reason, status, created_at, decided_at"
    };
}

fn conversation_row(r: &SqliteRow) -> CoreResult<Conversation> {
    Ok(Conversation {
        id: parse("conversation id", r.get::<&str, _>("id"))?,
        title: r.get("title"),
        created_at: time(r.get::<&str, _>("created_at"))?,
        updated_at: time(r.get::<&str, _>("updated_at"))?,
    })
}

fn message_row(r: &SqliteRow) -> CoreResult<AssistantMessage> {
    Ok(AssistantMessage {
        id: parse("message id", r.get::<&str, _>("id"))?,
        conversation_id: parse("conversation id", r.get::<&str, _>("conversation_id"))?,
        role: parse("role", r.get::<&str, _>("role"))?,
        kind: parse("message kind", r.get::<&str, _>("kind"))?,
        body: r.get("body"),
        links: serde_json::from_str(r.get::<&str, _>("links")).map_err(|e| corrupt("links", e))?,
        company_id: parse_opt("company id", r.get("company_id"))?,
        delegation_id: parse_opt("delegation id", r.get("delegation_id"))?,
        proposal_id: parse_opt("proposal id", r.get("proposal_id"))?,
        created_at: time(r.get::<&str, _>("created_at"))?,
    })
}

fn delegation_row(r: &SqliteRow) -> CoreResult<Delegation> {
    Ok(Delegation {
        id: parse("delegation id", r.get::<&str, _>("id"))?,
        conversation_id: parse("conversation id", r.get::<&str, _>("conversation_id"))?,
        request_message_id: parse_opt("message id", r.get("request_message_id"))?,
        kind: parse("delegation kind", r.get::<&str, _>("kind"))?,
        company_id: parse("company id", r.get::<&str, _>("company_id"))?,
        title: r.get("title"),
        detail: r.get("detail"),
        task_id: parse_opt::<TaskId>("task id", r.get("task_id"))?,
        plan_session_id: parse_opt::<PlanSessionId>("plan session id", r.get("plan_session_id"))?,
        last_reported: r.get("last_reported"),
        outcome: parse_opt("delegation outcome", r.get("outcome"))?,
        created_at: time(r.get::<&str, _>("created_at"))?,
        updated_at: time(r.get::<&str, _>("updated_at"))?,
        closed_at: time_opt(r.get("closed_at"))?,
    })
}

fn proposal_row(r: &SqliteRow) -> CoreResult<Proposal> {
    Ok(Proposal {
        id: parse("proposal id", r.get::<&str, _>("id"))?,
        conversation_id: parse("conversation id", r.get::<&str, _>("conversation_id"))?,
        request_message_id: parse_opt("message id", r.get("request_message_id"))?,
        actions: serde_json::from_str(r.get::<&str, _>("actions"))
            .map_err(|e| corrupt("proposal actions", e))?,
        reason: parse("proposal reason", r.get::<&str, _>("reason"))?,
        status: parse("proposal status", r.get::<&str, _>("status"))?,
        created_at: time(r.get::<&str, _>("created_at"))?,
        decided_at: time_opt(r.get("decided_at"))?,
    })
}

async fn insert_message<'e, E>(
    exec: E,
    conversation: ConversationId,
    m: NewMessage,
    at: DateTime<Utc>,
) -> CoreResult<AssistantMessage>
where
    E: sqlx::Executor<'e, Database = sqlx::Sqlite>,
{
    let msg = AssistantMessage {
        id: AssistantMessageId::new(),
        conversation_id: conversation,
        role: m.role,
        kind: m.kind,
        body: m.body,
        links: m.links,
        company_id: m.company_id,
        delegation_id: m.delegation_id,
        proposal_id: m.proposal_id,
        created_at: at,
    };
    sqlx::query(concat!(
        "INSERT INTO assistant_messages (",
        message_columns!(),
        ") VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)"
    ))
    .bind(msg.id.to_string())
    .bind(conversation.to_string())
    .bind(msg.role.as_str())
    .bind(msg.kind.as_str())
    .bind(&msg.body)
    .bind(serde_json::to_string(&msg.links).map_err(|e| CoreError::Internal(e.to_string()))?)
    .bind(msg.company_id.map(|c| c.to_string()))
    .bind(msg.delegation_id.map(|d| d.to_string()))
    .bind(msg.proposal_id.map(|p| p.to_string()))
    .bind(ts(at))
    .execute(exec)
    .await
    .map_err(db_err)?;
    Ok(msg)
}

impl Store {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    // --- conversations -------------------------------------------------

    pub async fn create_conversation(
        &self,
        title: &str,
        at: DateTime<Utc>,
    ) -> CoreResult<Conversation> {
        let c = Conversation {
            id: ConversationId::new(),
            title: title.to_string(),
            created_at: at,
            updated_at: at,
        };
        sqlx::query(
            "INSERT INTO assistant_conversations (id, title, created_at, updated_at) VALUES (?, ?, ?, ?)",
        )
        .bind(c.id.to_string())
        .bind(&c.title)
        .bind(ts(at))
        .bind(ts(at))
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(c)
    }

    pub async fn conversation(&self, id: ConversationId) -> CoreResult<Option<Conversation>> {
        sqlx::query("SELECT * FROM assistant_conversations WHERE id = ?")
            .bind(id.to_string())
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?
            .as_ref()
            .map(conversation_row)
            .transpose()
    }

    /// Oldest first.
    pub async fn conversations(&self) -> CoreResult<Vec<Conversation>> {
        sqlx::query("SELECT * FROM assistant_conversations ORDER BY created_at, id")
            .fetch_all(&self.pool)
            .await
            .map_err(db_err)?
            .iter()
            .map(conversation_row)
            .collect()
    }

    // --- messages ------------------------------------------------------

    pub async fn add_message(
        &self,
        conversation: ConversationId,
        m: NewMessage,
        at: DateTime<Utc>,
    ) -> CoreResult<AssistantMessage> {
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        let msg = insert_message(&mut *tx, conversation, m, at).await?;
        touch(&mut tx, conversation, at).await?;
        tx.commit().await.map_err(db_err)?;
        Ok(msg)
    }

    /// The last `limit` messages, oldest first.
    pub async fn recent_messages(
        &self,
        conversation: ConversationId,
        limit: i64,
    ) -> CoreResult<Vec<AssistantMessage>> {
        let mut rows: Vec<AssistantMessage> = sqlx::query(concat!(
            "SELECT ",
            message_columns!(),
            " FROM assistant_messages WHERE conversation_id = ?
             ORDER BY created_at DESC, id DESC LIMIT ?"
        ))
        .bind(conversation.to_string())
        .bind(limit)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?
        .iter()
        .map(message_row)
        .collect::<CoreResult<_>>()?;
        rows.reverse();
        Ok(rows)
    }

    /// Owner messages written since `since`, in every conversation.
    pub async fn owner_messages_since(&self, since: DateTime<Utc>) -> CoreResult<i64> {
        sqlx::query_scalar(
            "SELECT COUNT(*) FROM assistant_messages WHERE role = 'owner' AND created_at >= ?",
        )
        .bind(ts(since))
        .fetch_one(&self.pool)
        .await
        .map_err(db_err)
    }

    // --- delegations ---------------------------------------------------

    /// Record a delegation and its confirmation message together.
    pub async fn insert_delegation(
        &self,
        d: &Delegation,
        confirmation: NewMessage,
    ) -> CoreResult<AssistantMessage> {
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        sqlx::query(concat!(
            "INSERT INTO assistant_delegations (",
            delegation_columns!(),
            ") VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)"
        ))
        .bind(d.id.to_string())
        .bind(d.conversation_id.to_string())
        .bind(d.request_message_id.map(|m| m.to_string()))
        .bind(d.kind.as_str())
        .bind(d.company_id.to_string())
        .bind(&d.title)
        .bind(&d.detail)
        .bind(d.task_id.map(|t| t.to_string()))
        .bind(d.plan_session_id.map(|p| p.to_string()))
        .bind(&d.last_reported)
        .bind(d.outcome.map(DelegationOutcome::as_str))
        .bind(ts(d.created_at))
        .bind(ts(d.updated_at))
        .bind(d.closed_at.map(ts))
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;
        let msg = insert_message(&mut *tx, d.conversation_id, confirmation, d.created_at).await?;
        touch(&mut tx, d.conversation_id, d.created_at).await?;
        tx.commit().await.map_err(db_err)?;
        Ok(msg)
    }

    pub async fn delegation(&self, id: DelegationId) -> CoreResult<Option<Delegation>> {
        sqlx::query(concat!(
            "SELECT ",
            delegation_columns!(),
            " FROM assistant_delegations WHERE id = ?"
        ))
        .bind(id.to_string())
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?
        .as_ref()
        .map(delegation_row)
        .transpose()
    }

    /// Delegations still followed (oldest first), or all of them.
    pub async fn delegations(&self, open_only: bool) -> CoreResult<Vec<Delegation>> {
        sqlx::query(concat!(
            "SELECT ",
            delegation_columns!(),
            " FROM assistant_delegations WHERE (? = 0 OR closed_at IS NULL) ORDER BY created_at, id"
        ))
        .bind(open_only)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?
        .iter()
        .map(delegation_row)
        .collect()
    }

    pub async fn open_delegations_for_task(&self, task: TaskId) -> CoreResult<Vec<Delegation>> {
        sqlx::query(concat!(
            "SELECT ",
            delegation_columns!(),
            " FROM assistant_delegations WHERE task_id = ? AND closed_at IS NULL"
        ))
        .bind(task.to_string())
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?
        .iter()
        .map(delegation_row)
        .collect()
    }

    /// Delegations made since `since`.
    pub async fn delegations_since(&self, since: DateTime<Utc>) -> CoreResult<i64> {
        sqlx::query_scalar("SELECT COUNT(*) FROM assistant_delegations WHERE created_at >= ?")
            .bind(ts(since))
            .fetch_one(&self.pool)
            .await
            .map_err(db_err)
    }

    pub async fn set_plan_session(
        &self,
        id: DelegationId,
        session: PlanSessionId,
        at: DateTime<Utc>,
    ) -> CoreResult<()> {
        sqlx::query(
            "UPDATE assistant_delegations SET plan_session_id = ?, updated_at = ? WHERE id = ? AND plan_session_id IS NULL",
        )
        .bind(session.to_string())
        .bind(ts(at))
        .bind(id.to_string())
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(())
    }

    /// Write a report for a delegation unless the same state was already
    /// reported or the delegation is closed. Atomic: concurrent followers
    /// cannot report the same state twice. `None` when nothing was written.
    pub async fn report(
        &self,
        update: ReportUpdate<'_>,
        conversation: ConversationId,
        message: NewMessage,
        at: DateTime<Utc>,
    ) -> CoreResult<Option<AssistantMessage>> {
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        let changed = sqlx::query(
            "UPDATE assistant_delegations
             SET last_reported = ?, updated_at = ?,
                 closed_at = CASE WHEN ? IS NULL THEN closed_at ELSE ? END,
                 outcome = COALESCE(?, outcome)
             WHERE id = ? AND closed_at IS NULL AND (last_reported IS NULL OR last_reported <> ?)",
        )
        .bind(update.key)
        .bind(ts(at))
        .bind(update.close.map(DelegationOutcome::as_str))
        .bind(update.close.map(|_| ts(at)))
        .bind(update.close.map(DelegationOutcome::as_str))
        .bind(update.delegation.to_string())
        .bind(update.key)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?
        .rows_affected();
        if changed == 0 {
            return Ok(None);
        }
        let msg = insert_message(&mut *tx, conversation, message, at).await?;
        touch(&mut tx, conversation, at).await?;
        tx.commit().await.map_err(db_err)?;
        Ok(Some(msg))
    }

    // --- proposals -----------------------------------------------------

    pub async fn insert_proposal(
        &self,
        p: &Proposal,
        message: NewMessage,
    ) -> CoreResult<AssistantMessage> {
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        sqlx::query(concat!(
            "INSERT INTO assistant_proposals (",
            proposal_columns!(),
            ") VALUES (?, ?, ?, ?, ?, ?, ?, ?)"
        ))
        .bind(p.id.to_string())
        .bind(p.conversation_id.to_string())
        .bind(p.request_message_id.map(|m| m.to_string()))
        .bind(serde_json::to_string(&p.actions).map_err(|e| CoreError::Internal(e.to_string()))?)
        .bind(p.reason.as_str())
        .bind(p.status.as_str())
        .bind(ts(p.created_at))
        .bind(p.decided_at.map(ts))
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;
        let msg = insert_message(&mut *tx, p.conversation_id, message, p.created_at).await?;
        touch(&mut tx, p.conversation_id, p.created_at).await?;
        tx.commit().await.map_err(db_err)?;
        Ok(msg)
    }

    pub async fn proposal(&self, id: ProposalId) -> CoreResult<Option<Proposal>> {
        sqlx::query(concat!(
            "SELECT ",
            proposal_columns!(),
            " FROM assistant_proposals WHERE id = ?"
        ))
        .bind(id.to_string())
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?
        .as_ref()
        .map(proposal_row)
        .transpose()
    }

    /// Proposals oldest first: only the open ones, or all with their decision.
    pub async fn proposals(&self, open_only: bool) -> CoreResult<Vec<Proposal>> {
        sqlx::query(concat!(
            "SELECT ",
            proposal_columns!(),
            " FROM assistant_proposals WHERE (? = 0 OR status = 'open') ORDER BY created_at, id"
        ))
        .bind(open_only)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?
        .iter()
        .map(proposal_row)
        .collect()
    }

    pub async fn open_proposals(&self) -> CoreResult<Vec<Proposal>> {
        sqlx::query(concat!(
            "SELECT ",
            proposal_columns!(),
            " FROM assistant_proposals WHERE status = 'open' ORDER BY created_at, id"
        ))
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?
        .iter()
        .map(proposal_row)
        .collect()
    }

    /// Move an open proposal to `to`. False if it was no longer open.
    pub async fn decide_proposal(
        &self,
        id: ProposalId,
        to: ProposalStatus,
        at: DateTime<Utc>,
    ) -> CoreResult<bool> {
        let n = sqlx::query(
            "UPDATE assistant_proposals SET status = ?, decided_at = ? WHERE id = ? AND status = 'open'",
        )
        .bind(to.as_str())
        .bind(ts(at))
        .bind(id.to_string())
        .execute(&self.pool)
        .await
        .map_err(db_err)?
        .rows_affected();
        Ok(n == 1)
    }
}

async fn touch(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    conversation: ConversationId,
    at: DateTime<Utc>,
) -> CoreResult<()> {
    sqlx::query("UPDATE assistant_conversations SET updated_at = ? WHERE id = ?")
        .bind(ts(at))
        .bind(conversation.to_string())
        .execute(&mut **tx)
        .await
        .map_err(db_err)?;
    Ok(())
}
