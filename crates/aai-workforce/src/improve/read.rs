//! Reading the learning loop: items with their history, failures, and what
//! the task history says about each employee's work.

use super::measure::TaskRecord;
use super::model::{
    FailureItem, LearnedAction, LearnedEvent, LearnedId, LearnedItem, LearnedKind, LearnedState,
    undoable,
};
use super::store::{ImproveStore, RECORDED, WORK_KIND, internal};
use aai_core::id::{CompanyId, EmployeeId, TaskId};
use aai_core::{CoreError, CoreResult};
use aai_storage::parse_ts;
use aai_tasks::{Actor, TaskStatus};
use chrono::{DateTime, Utc};
use serde_json::Value;
use sqlx::Row;
use sqlx::sqlite::SqliteRow;
use std::collections::HashMap;
use uuid::Uuid;

/// Items a page shows at most.
const LIST_LIMIT: i64 = 300;
/// Failures a page shows at most.
const FAILURE_LIMIT: i64 = 50;

/// Which items to load.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Pick {
    Company(CompanyId),
    Employee(EmployeeId),
    Item(LearnedId),
    /// What was learned from a task.
    LearnedFrom(TaskId),
    /// What was in use in a task's runs.
    GivenTo(TaskId),
}

fn text(row: &SqliteRow, column: &str) -> CoreResult<String> {
    row.try_get(column).map_err(internal)
}

fn maybe(row: &SqliteRow, column: &str) -> CoreResult<Option<String>> {
    row.try_get(column).map_err(internal)
}

fn id<T: From<Uuid>>(row: &SqliteRow, column: &str) -> CoreResult<T> {
    text(row, column)?
        .parse::<Uuid>()
        .map(T::from)
        .map_err(internal)
}

fn maybe_id<T: From<Uuid>>(row: &SqliteRow, column: &str) -> CoreResult<Option<T>> {
    maybe(row, column)?
        .map(|v| v.parse::<Uuid>().map(T::from).map_err(internal))
        .transpose()
}

fn at(row: &SqliteRow, column: &str) -> CoreResult<DateTime<Utc>> {
    Ok(parse_ts(&text(row, column)?)?)
}

fn count(row: &SqliteRow, column: &str) -> CoreResult<u32> {
    let n: i64 = row.try_get(column).map_err(internal)?;
    Ok(u32::try_from(n).unwrap_or(u32::MAX))
}

fn known<T>(parsed: Option<T>, what: &str) -> CoreResult<T> {
    parsed.ok_or_else(|| internal(format!("unknown {what}")))
}

fn event(r: &SqliteRow) -> CoreResult<LearnedEvent> {
    let detail: Value = serde_json::from_str(&text(r, "detail")?).map_err(internal)?;
    Ok(LearnedEvent {
        at: at(r, "at")?,
        by_owner: text(r, "actor")? == "owner",
        action: known(LearnedAction::parse(&text(r, "action")?), "step")?,
        measure: detail
            .get("measure")
            .and_then(|m| serde_json::from_value(m.clone()).ok()),
        detail,
    })
}

impl ImproveStore {
    /// Items with their history, newest first. `measure` is not filled in.
    pub(crate) async fn items(&self, pick: Pick) -> CoreResult<Vec<LearnedItem>> {
        let (which, bind) = match pick {
            Pick::Company(c) => ("l.company_id = ?1", c.to_string()),
            Pick::Employee(e) => ("l.employee_id = ?1", e.to_string()),
            Pick::Item(i) => ("l.id = ?1", i.to_string()),
            Pick::LearnedFrom(t) => (
                "(l.task_id = ?1 OR l.id IN (SELECT learned_id FROM work_failures WHERE task_id = ?1))",
                t.to_string(),
            ),
            Pick::GivenTo(t) => (
                "l.id IN (SELECT learned_id FROM learned_uses WHERE task_id = ?1)",
                t.to_string(),
            ),
        };
        let limit = match pick {
            Pick::Company(_) => LIST_LIMIT,
            _ => -1,
        };
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT l.*, e.name AS employee_name, t.title AS task_title, se.name AS shared_from_name, \
                    COALESCE(m.title, l.kept_title, '') AS title, COALESCE(m.content, l.kept_text, '') AS body, \
                    MAX((SELECT COUNT(*) FROM memory_lesson_occurrences o WHERE o.memory_id = l.memory_id), \
                        (SELECT COUNT(*) FROM work_failures f WHERE f.learned_id = l.id), 1) AS times, \
                    (SELECT COUNT(DISTINCT u.task_id) FROM learned_uses u \
                      WHERE u.learned_id = l.id AND u.task_id IS NOT l.task_id) AS given_to \
             FROM learned_items l JOIN employees e ON e.id = l.employee_id \
             LEFT JOIN tasks t ON t.id = l.task_id LEFT JOIN memories m ON m.id = l.memory_id \
             LEFT JOIN learned_items s ON s.id = l.shared_from LEFT JOIN employees se ON se.id = s.employee_id \
             WHERE {which} ORDER BY l.created_at DESC, l.id DESC LIMIT {limit}"
        )))
        .bind(&bind)
        .fetch_all(&self.pool)
        .await
        .map_err(internal)?;
        let mut history: HashMap<String, Vec<LearnedEvent>> = HashMap::new();
        for r in sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT h.* FROM learned_events h JOIN learned_items l ON l.id = h.learned_id WHERE {which} ORDER BY h.seq"
        )))
        .bind(&bind)
        .fetch_all(&self.pool)
        .await
        .map_err(internal)?
        {
            history
                .entry(text(&r, "learned_id")?)
                .or_default()
                .push(event(&r)?);
        }
        rows.iter()
            .map(|r| {
                let history = history.remove(&text(r, "id")?).unwrap_or_default();
                Ok(LearnedItem {
                    id: id(r, "id")?,
                    company_id: id(r, "company_id")?,
                    employee_id: id(r, "employee_id")?,
                    employee_name: text(r, "employee_name")?,
                    kind: known(LearnedKind::parse(&text(r, "kind")?), "kind")?,
                    rule: text(r, "rule")?,
                    tool: maybe(r, "tool")?,
                    state: known(LearnedState::parse(&text(r, "state")?), "state")?,
                    decided_by_owner: text(r, "decided_by")? == "owner",
                    text: text(r, "body")?,
                    edited: r.try_get("edited").map_err(internal)?,
                    task_id: maybe_id(r, "task_id")?,
                    task_title: maybe(r, "task_title")?,
                    created_at: at(r, "created_at")?,
                    times: count(r, "times")?,
                    given_to: count(r, "given_to")?,
                    measure: None,
                    shared_from: maybe(r, "shared_from_name")?,
                    share_with: Vec::new(),
                    can_undo: undoable(&history).map(|e| e.action),
                    history,
                    work_kind: text(r, "work_kind")?,
                    memory_id: maybe(r, "memory_id")?
                        .map(|v| v.parse().map_err(internal))
                        .transpose()?,
                    title: text(r, "title")?,
                    signature: maybe(r, "signature")?,
                    in_use_since: at(r, "in_use_since")?,
                })
            })
            .collect()
    }

    pub(crate) async fn item(&self, item: LearnedId) -> CoreResult<LearnedItem> {
        self.items(Pick::Item(item))
            .await?
            .pop()
            .ok_or_else(|| CoreError::not_found("lesson", item))
    }

    /// The employee's newest item about this problem, whatever its state.
    pub(crate) async fn find(
        &self,
        employee: EmployeeId,
        signature: &str,
    ) -> CoreResult<Option<LearnedId>> {
        let row = sqlx::query(
            "SELECT id FROM learned_items WHERE employee_id = ? AND signature = ? \
             ORDER BY created_at DESC, id DESC LIMIT 1",
        )
        .bind(employee.to_string())
        .bind(signature)
        .fetch_optional(&self.pool)
        .await
        .map_err(internal)?;
        row.map(|r| id(&r, "id")).transpose()
    }

    /// First time each task was given the item, no earlier than `since`.
    pub(crate) async fn given(
        &self,
        item: LearnedId,
        since: DateTime<Utc>,
    ) -> CoreResult<HashMap<TaskId, DateTime<Utc>>> {
        let rows = sqlx::query(
            "SELECT task_id, MIN(at) AS at FROM learned_uses WHERE learned_id = ? AND at >= ? GROUP BY task_id",
        )
        .bind(item.to_string())
        .bind(aai_storage::ts(since))
        .fetch_all(&self.pool)
        .await
        .map_err(internal)?;
        rows.iter()
            .map(|r| Ok((id(r, "task_id")?, at(r, "at")?)))
            .collect()
    }

    /// What the records say about every task now assigned to each employee
    /// of the company, or to one of them.
    pub(crate) async fn task_records(
        &self,
        company: CompanyId,
        employee: Option<EmployeeId>,
    ) -> CoreResult<HashMap<EmployeeId, HashMap<TaskId, TaskRecord>>> {
        let mut out: HashMap<EmployeeId, HashMap<TaskId, TaskRecord>> = HashMap::new();
        let who = employee.map(|e| e.to_string());
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT t.id AS task_id, t.assignee_id, {WORK_KIND} AS work_kind, {RECORDED} AS recorded, h.from_status, h.to_status, h.at, h.actor \
             FROM tasks t JOIN task_status_history h ON h.task_id = t.id \
             WHERE t.company_id = ?1 AND t.assignee_id IS NOT NULL AND (?2 IS NULL OR t.assignee_id = ?2) \
               AND h.to_status IN ('reviewing', 'testing', 'completed', 'in_progress', 'assigned', 'ready') \
             ORDER BY h.seq"
        )))
        .bind(company.to_string())
        .bind(&who)
        .fetch_all(&self.pool)
        .await
        .map_err(internal)?;
        for r in &rows {
            let assignee: EmployeeId = id(r, "assignee_id")?;
            let record = out
                .entry(assignee)
                .or_default()
                .entry(id(r, "task_id")?)
                .or_default();
            record.work_kind = text(r, "work_kind")?;
            record.recorded = r.try_get("recorded").map_err(internal)?;
            let when = at(r, "at")?;
            let from = maybe(r, "from_status")?
                .map(|v| v.parse::<TaskStatus>().map_err(internal))
                .transpose()?;
            let to: TaskStatus = text(r, "to_status")?.parse().map_err(internal)?;
            let actor: Actor = serde_json::from_str(&text(r, "actor")?).map_err(internal)?;
            let in_review = matches!(from, Some(TaskStatus::Reviewing | TaskStatus::Testing));
            // The same rule as the review numbers on the employee's page.
            let reviewed = in_review && actor.employee() != Some(assignee);
            match to {
                TaskStatus::Completed if reviewed => record.accepted.push(when),
                TaskStatus::Completed => record.done.push(when),
                TaskStatus::Reviewing | TaskStatus::Testing if !in_review => record.done.push(when),
                TaskStatus::InProgress | TaskStatus::Assigned | TaskStatus::Ready if reviewed => {
                    record.sent_back.push(when);
                }
                _ => {}
            }
        }
        let rows = sqlx::query(
            "SELECT employee_id, task_id, signature, at FROM work_failures \
             WHERE company_id = ?1 AND rule <> 'sent_back' AND (?2 IS NULL OR employee_id = ?2)",
        )
        .bind(company.to_string())
        .bind(&who)
        .fetch_all(&self.pool)
        .await
        .map_err(internal)?;
        for r in &rows {
            let task: TaskId = id(r, "task_id")?;
            // Reassigned since: the record above is someone else's now.
            if let Some(record) = out
                .get_mut(&id::<EmployeeId>(r, "employee_id")?)
                .and_then(|t| t.get_mut(&task))
            {
                record.failures.push((text(r, "signature")?, at(r, "at")?));
            }
        }
        Ok(out)
    }

    /// The latest work that went wrong, newest first.
    pub(crate) async fn failures(&self, company: CompanyId) -> CoreResult<Vec<FailureItem>> {
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT f.*, e.name AS employee_name, t.title AS task_title FROM work_failures f \
             JOIN employees e ON e.id = f.employee_id JOIN tasks t ON t.id = f.task_id \
             WHERE f.company_id = ? ORDER BY f.at DESC, f.id DESC LIMIT {FAILURE_LIMIT}"
        )))
        .bind(company.to_string())
        .fetch_all(&self.pool)
        .await
        .map_err(internal)?;
        rows.iter()
            .map(|r| {
                Ok(FailureItem {
                    id: id(r, "id")?,
                    employee_id: id(r, "employee_id")?,
                    employee_name: text(r, "employee_name")?,
                    task_id: id(r, "task_id")?,
                    task_title: text(r, "task_title")?,
                    at: at(r, "at")?,
                    rule: text(r, "rule")?,
                    cause: text(r, "cause")?,
                    facts: serde_json::from_str(&text(r, "facts")?).map_err(internal)?,
                    learned_id: maybe_id(r, "learned_id")?,
                })
            })
            .collect()
    }

    /// Names of the employees whose learning is switched off.
    pub(crate) async fn switched_off(&self, company: CompanyId) -> CoreResult<Vec<String>> {
        sqlx::query_scalar(
            "SELECT e.name FROM employee_learning_settings s JOIN employees e ON e.id = s.employee_id \
             WHERE s.enabled = 0 AND e.company_id = ? ORDER BY e.name",
        )
        .bind(company.to_string())
        .fetch_all(&self.pool)
        .await
        .map_err(internal)
    }

    pub(crate) async fn company_of(&self, employee: EmployeeId) -> CoreResult<CompanyId> {
        let row = sqlx::query("SELECT company_id FROM employees WHERE id = ?")
            .bind(employee.to_string())
            .fetch_optional(&self.pool)
            .await
            .map_err(internal)?
            .ok_or_else(|| CoreError::not_found("employee", employee))?;
        id(&row, "company_id")
    }
}
