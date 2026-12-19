//! SQLite persistence for routes and clarifications (migration 0040).

use crate::model::*;
use crate::routing::*;
use crate::store::{
    NewMessage, Store, corrupt, db_err, delegation_row, insert_delegation_row, insert_message,
    insert_proposal_row, parse, parse_opt, time, time_opt, touch,
};
use aai_core::id::CompanyId;
use aai_core::{CoreError, CoreResult};
use aai_storage::ts;
use chrono::{DateTime, Utc};
use sqlx::Row;
use sqlx::sqlite::SqliteRow;

const INSERT_ROUTE: &str = "INSERT INTO assistant_routes (id, conversation_id, request_message_id, \
     delegation_id, proposal_id, position, company_id, employee_id, reason, reason_source, \
     confidence, decided_by, created_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)";

const ROUTES_OF_PROPOSAL: &str = "SELECT id, conversation_id, request_message_id, delegation_id, \
     proposal_id, position, company_id, employee_id, reason, reason_source, confidence, decided_by, \
     created_at FROM assistant_routes WHERE proposal_id = ? ORDER BY position";

/// Delegations newest first with their route, company and employee.
/// `?1` company filter (NULL for all), `?2` limit.
const DELEGATION_HISTORY: &str = "SELECT d.id, d.conversation_id, d.request_message_id, d.kind, \
     d.company_id, d.title, d.detail, d.task_id, d.plan_session_id, d.last_reported, d.outcome, \
     d.created_at, d.updated_at, d.closed_at, \
     c.name AS company_name, e.name AS employee_name, \
     r.id AS r_id, r.proposal_id AS r_proposal_id, r.position AS r_position, \
     r.employee_id AS r_employee_id, r.reason AS r_reason, r.reason_source AS r_reason_source, \
     r.confidence AS r_confidence, r.decided_by AS r_decided_by, r.created_at AS r_created_at \
     FROM assistant_delegations d \
     JOIN companies c ON c.id = d.company_id \
     LEFT JOIN assistant_routes r ON r.delegation_id = d.id \
     LEFT JOIN employees e ON e.id = r.employee_id \
     WHERE (?1 IS NULL OR d.company_id = ?1) \
     ORDER BY d.created_at DESC, d.id DESC LIMIT ?2";

const CLARIFICATION_COLUMNS_INSERT: &str = "INSERT INTO assistant_clarifications (id, \
     conversation_id, request_message_id, message_id, topic, question, candidates, \
     suggested_company_id, reason, pending_action, status, answer_message_id, delegation_id, \
     created_at, resolved_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)";

const CLARIFICATION_BY_ID: &str = "SELECT * FROM assistant_clarifications WHERE id = ?";

/// `?1` awaiting only (0/1), `?2` conversation filter (NULL for all).
const CLARIFICATIONS: &str = "SELECT * FROM assistant_clarifications \
     WHERE (?1 = 0 OR status = 'awaiting') AND (?2 IS NULL OR conversation_id = ?2) \
     ORDER BY created_at, id";

const ANSWER_CLARIFICATIONS: &str = "UPDATE assistant_clarifications \
     SET status = 'answered', answer_message_id = ?, resolved_at = ? \
     WHERE conversation_id = ? AND status = 'awaiting'";

const CLOSE_CLARIFICATION: &str = "UPDATE assistant_clarifications \
     SET status = ?, resolved_at = ? WHERE id = ? AND status = 'awaiting'";

const SET_CLARIFICATION_DELEGATION: &str =
    "UPDATE assistant_clarifications SET delegation_id = ? WHERE id = ?";

fn json<T: serde::Serialize>(v: &T) -> CoreResult<String> {
    serde_json::to_string(v).map_err(|e| CoreError::Internal(e.to_string()))
}

async fn insert_route<'e, E>(exec: E, r: &DelegationRoute) -> CoreResult<()>
where
    E: sqlx::Executor<'e, Database = sqlx::Sqlite>,
{
    sqlx::query(INSERT_ROUTE)
        .bind(r.id.to_string())
        .bind(r.conversation_id.to_string())
        .bind(r.request_message_id.map(|m| m.to_string()))
        .bind(r.delegation_id.map(|d| d.to_string()))
        .bind(r.proposal_id.map(|p| p.to_string()))
        .bind(r.position)
        .bind(r.company_id.to_string())
        .bind(r.employee_id.map(|e| e.to_string()))
        .bind(&r.reason)
        .bind(r.reason_source.as_str())
        .bind(r.confidence.as_str())
        .bind(r.decided_by.as_str())
        .bind(ts(r.created_at))
        .execute(exec)
        .await
        .map_err(db_err)?;
    Ok(())
}

fn route_row(r: &SqliteRow) -> CoreResult<DelegationRoute> {
    Ok(DelegationRoute {
        id: parse("route id", r.get::<&str, _>("id"))?,
        conversation_id: parse("conversation id", r.get::<&str, _>("conversation_id"))?,
        request_message_id: parse_opt("message id", r.get("request_message_id"))?,
        delegation_id: parse_opt("delegation id", r.get("delegation_id"))?,
        proposal_id: parse_opt("proposal id", r.get("proposal_id"))?,
        position: r.get("position"),
        company_id: parse("company id", r.get::<&str, _>("company_id"))?,
        employee_id: parse_opt("employee id", r.get("employee_id"))?,
        reason: r.get("reason"),
        reason_source: parse("reason source", r.get::<&str, _>("reason_source"))?,
        confidence: parse("route confidence", r.get::<&str, _>("confidence"))?,
        decided_by: parse("route decider", r.get::<&str, _>("decided_by"))?,
        created_at: time(r.get::<&str, _>("created_at"))?,
    })
}

fn history_row(r: &SqliteRow) -> CoreResult<DelegationRecord> {
    let delegation = delegation_row(r)?;
    let route_id: Option<String> = r.get("r_id");
    let route = match route_id {
        None => None,
        Some(id) => Some(DelegationRoute {
            id: parse("route id", &id)?,
            conversation_id: delegation.conversation_id,
            request_message_id: delegation.request_message_id,
            delegation_id: Some(delegation.id),
            proposal_id: parse_opt("proposal id", r.get("r_proposal_id"))?,
            position: r.get("r_position"),
            company_id: delegation.company_id,
            employee_id: parse_opt("employee id", r.get("r_employee_id"))?,
            reason: r.get("r_reason"),
            reason_source: parse("reason source", r.get::<&str, _>("r_reason_source"))?,
            confidence: parse("route confidence", r.get::<&str, _>("r_confidence"))?,
            decided_by: parse("route decider", r.get::<&str, _>("r_decided_by"))?,
            created_at: time(r.get::<&str, _>("r_created_at"))?,
        }),
    };
    Ok(DelegationRecord {
        company_name: r.get("company_name"),
        employee_id: route.as_ref().and_then(|r| r.employee_id),
        employee_name: r.get("employee_name"),
        delegation,
        route,
    })
}

fn clarification_row(r: &SqliteRow) -> CoreResult<Clarification> {
    let pending: Option<String> = r.get("pending_action");
    Ok(Clarification {
        id: parse("clarification id", r.get::<&str, _>("id"))?,
        conversation_id: parse("conversation id", r.get::<&str, _>("conversation_id"))?,
        request_message_id: parse_opt("message id", r.get("request_message_id"))?,
        message_id: parse_opt("message id", r.get("message_id"))?,
        topic: parse("clarification topic", r.get::<&str, _>("topic"))?,
        question: r.get("question"),
        candidates: serde_json::from_str(r.get::<&str, _>("candidates"))
            .map_err(|e| corrupt("clarification candidates", e))?,
        suggested_company_id: parse_opt("company id", r.get("suggested_company_id"))?,
        reason: r.get("reason"),
        pending_action: pending
            .map(|p| serde_json::from_str(&p))
            .transpose()
            .map_err(|e| corrupt("clarification action", e))?,
        status: parse("clarification status", r.get::<&str, _>("status"))?,
        answer_message_id: parse_opt("message id", r.get("answer_message_id"))?,
        delegation_id: parse_opt("delegation id", r.get("delegation_id"))?,
        created_at: time(r.get::<&str, _>("created_at"))?,
        resolved_at: time_opt(r.get("resolved_at"))?,
    })
}

impl Store {
    /// Record a delegation, its route and its confirmation message together.
    pub(crate) async fn insert_delegation_routed(
        &self,
        d: &Delegation,
        route: &DelegationRoute,
        confirmation: NewMessage,
    ) -> CoreResult<AssistantMessage> {
        let mut route = route.clone();
        route.delegation_id = Some(d.id);
        route.proposal_id = None;
        let mut tx = aai_storage::begin_write(self.pool())
            .await
            .map_err(db_err)?;
        insert_delegation_row(&mut *tx, d).await?;
        insert_route(&mut *tx, &route).await?;
        let msg = insert_message(&mut *tx, d.conversation_id, confirmation, d.created_at).await?;
        touch(&mut tx, d.conversation_id, d.created_at).await?;
        tx.commit().await.map_err(db_err)?;
        Ok(msg)
    }

    /// Record a proposal, the route of each of its delegations (by
    /// position) and its message together.
    pub(crate) async fn insert_proposal_routed(
        &self,
        p: &Proposal,
        routes: &[DelegationRoute],
        message: NewMessage,
    ) -> CoreResult<AssistantMessage> {
        let mut tx = aai_storage::begin_write(self.pool())
            .await
            .map_err(db_err)?;
        insert_proposal_row(&mut *tx, p).await?;
        for (i, r) in routes.iter().enumerate() {
            let mut r = r.clone();
            r.delegation_id = None;
            r.proposal_id = Some(p.id);
            r.position = i64::try_from(i).map_err(|e| CoreError::Internal(e.to_string()))?;
            insert_route(&mut *tx, &r).await?;
        }
        let msg = insert_message(&mut *tx, p.conversation_id, message, p.created_at).await?;
        touch(&mut tx, p.conversation_id, p.created_at).await?;
        tx.commit().await.map_err(db_err)?;
        Ok(msg)
    }

    pub(crate) async fn proposal_routes(&self, id: ProposalId) -> CoreResult<Vec<DelegationRoute>> {
        sqlx::query(ROUTES_OF_PROPOSAL)
            .bind(id.to_string())
            .fetch_all(self.pool())
            .await
            .map_err(db_err)?
            .iter()
            .map(route_row)
            .collect()
    }

    pub(crate) async fn delegation_history(
        &self,
        company: Option<CompanyId>,
        limit: i64,
    ) -> CoreResult<Vec<DelegationRecord>> {
        sqlx::query(DELEGATION_HISTORY)
            .bind(company.map(|c| c.to_string()))
            .bind(limit)
            .fetch_all(self.pool())
            .await
            .map_err(db_err)?
            .iter()
            .map(history_row)
            .collect()
    }

    /// Record a clarification and the clarify message that asks it.
    pub(crate) async fn insert_clarification(
        &self,
        c: &mut Clarification,
        message: NewMessage,
    ) -> CoreResult<AssistantMessage> {
        let mut tx = aai_storage::begin_write(self.pool())
            .await
            .map_err(db_err)?;
        let msg = insert_message(&mut *tx, c.conversation_id, message, c.created_at).await?;
        c.message_id = Some(msg.id);
        sqlx::query(CLARIFICATION_COLUMNS_INSERT)
            .bind(c.id.to_string())
            .bind(c.conversation_id.to_string())
            .bind(c.request_message_id.map(|m| m.to_string()))
            .bind(c.message_id.map(|m| m.to_string()))
            .bind(c.topic.as_str())
            .bind(&c.question)
            .bind(json(&c.candidates)?)
            .bind(c.suggested_company_id.map(|s| s.to_string()))
            .bind(&c.reason)
            .bind(c.pending_action.as_ref().map(json).transpose()?)
            .bind(c.status.as_str())
            .bind(c.answer_message_id.map(|m| m.to_string()))
            .bind(c.delegation_id.map(|d| d.to_string()))
            .bind(ts(c.created_at))
            .bind(c.resolved_at.map(ts))
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;
        touch(&mut tx, c.conversation_id, c.created_at).await?;
        tx.commit().await.map_err(db_err)?;
        Ok(msg)
    }

    pub(crate) async fn clarification(
        &self,
        id: ClarificationId,
    ) -> CoreResult<Option<Clarification>> {
        sqlx::query(CLARIFICATION_BY_ID)
            .bind(id.to_string())
            .fetch_optional(self.pool())
            .await
            .map_err(db_err)?
            .as_ref()
            .map(clarification_row)
            .transpose()
    }

    pub(crate) async fn clarifications(
        &self,
        awaiting_only: bool,
        conversation: Option<ConversationId>,
    ) -> CoreResult<Vec<Clarification>> {
        sqlx::query(CLARIFICATIONS)
            .bind(awaiting_only)
            .bind(conversation.map(|c| c.to_string()))
            .fetch_all(self.pool())
            .await
            .map_err(db_err)?
            .iter()
            .map(clarification_row)
            .collect()
    }

    /// The owner wrote again: every awaiting clarification of the
    /// conversation counts as answered by that message.
    pub(crate) async fn answer_clarifications(
        &self,
        conversation: ConversationId,
        answer: AssistantMessageId,
        at: DateTime<Utc>,
    ) -> CoreResult<u64> {
        Ok(sqlx::query(ANSWER_CLARIFICATIONS)
            .bind(answer.to_string())
            .bind(ts(at))
            .bind(conversation.to_string())
            .execute(self.pool())
            .await
            .map_err(db_err)?
            .rows_affected())
    }

    /// Move an awaiting clarification to `to`. False if it was no longer awaiting.
    pub(crate) async fn close_clarification(
        &self,
        id: ClarificationId,
        to: ClarificationStatus,
        at: DateTime<Utc>,
    ) -> CoreResult<bool> {
        Ok(sqlx::query(CLOSE_CLARIFICATION)
            .bind(to.as_str())
            .bind(ts(at))
            .bind(id.to_string())
            .execute(self.pool())
            .await
            .map_err(db_err)?
            .rows_affected()
            == 1)
    }

    pub(crate) async fn set_clarification_delegation(
        &self,
        id: ClarificationId,
        delegation: DelegationId,
    ) -> CoreResult<()> {
        sqlx::query(SET_CLARIFICATION_DELEGATION)
            .bind(delegation.to_string())
            .bind(id.to_string())
            .execute(self.pool())
            .await
            .map_err(db_err)?;
        Ok(())
    }
}
