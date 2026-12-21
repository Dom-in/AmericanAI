//! Rows of the learning loop (migration `0129_learning_loop.sql`): writing.
//! Reading is in [`super::read`].
//!
//! The text of a lesson in use lives in `memories` only. Taking it out of use
//! moves the text here and deletes the memory in one transaction, so there is
//! no moment in which a run could still find it.

use super::cause::{Diagnosis, FailureFacts};
use super::measure::Measure;
use super::model::{LearnedAction, LearnedId, LearnedItem, LearnedKind, LearnedState};
use aai_core::id::{CompanyId, EmployeeId, RunId, TaskId};
use aai_core::{CoreError, CoreResult};
use aai_memory::MemoryId;
use aai_storage::{begin_write, ts};
use serde_json::{Value, json};
use sqlx::{Sqlite, SqlitePool, Transaction};
use uuid::Uuid;

/// The kind of work of task `t`: a kind of its own if it has one, else its
/// category. A plan writes the category's name in both places; the owner
/// changes the category, so that one counts.
pub(super) const WORK_KIND: &str = "COALESCE(CASE WHEN json_valid(t.spec) AND json_extract(t.spec, '$.kind') NOT IN \
    ('', 'feature', 'bug', 'improvement', 'research', 'tech_debt', 'infrastructure', 'documentation', 'testing', \
     'release', 'writing', 'design', 'communication', 'analysis', 'other') \
    THEN json_extract(t.spec, '$.kind') END, t.category)";

/// Answers to a message in the chat (aai-app `CHAT_REPLY_KIND`): talk, not
/// work that can be compared or repeated.
pub(super) const CHAT_REPLY: &str = "chat_reply";

/// Whether failures of task `t` were being recorded from its start.
pub(super) const RECORDED: &str = "(t.created_at >= (SELECT MAX(at) FROM learning_started) AND NOT EXISTS \
    (SELECT 1 FROM employee_learning_settings s WHERE s.employee_id = t.assignee_id AND s.updated_at > t.created_at))";

/// A new row of `learned_items`.
#[derive(Debug, Clone)]
pub(crate) struct NewItem<'a> {
    pub employee: EmployeeId,
    pub kind: LearnedKind,
    pub rule: &'a str,
    pub tool: Option<&'a str>,
    pub signature: Option<&'a str>,
    pub task: TaskId,
    pub memory: Option<MemoryId>,
    /// The owner wrote it: it stays until the owner says otherwise.
    pub by_owner: bool,
}

#[derive(Debug, Clone)]
pub(crate) struct NewFailure<'a> {
    pub employee: EmployeeId,
    pub task: TaskId,
    pub run: Option<RunId>,
    pub decision_ref: &'a str,
    pub diagnosis: &'a Diagnosis,
    pub facts: &'a FailureFacts,
}

/// A change to an item that stays in use, or goes back in use.
#[derive(Debug, Clone)]
pub(crate) struct InUse {
    pub state: LearnedState,
    pub decided_by_owner: bool,
    pub memory: Option<MemoryId>,
    /// Later work counts from now on.
    pub restart_count: bool,
}

/// One entry for the improvement history.
#[derive(Debug, Clone)]
pub(crate) struct Step {
    pub by_owner: bool,
    pub action: LearnedAction,
    pub detail: Value,
}

impl Step {
    pub(crate) fn owner(action: LearnedAction, detail: Value) -> Self {
        Self {
            by_owner: true,
            action,
            detail,
        }
    }

    pub(crate) fn system(action: LearnedAction, detail: Value) -> Self {
        Self {
            by_owner: false,
            action,
            detail,
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct ImproveStore {
    pub(super) pool: SqlitePool,
}

pub(super) fn internal(message: impl std::fmt::Display) -> CoreError {
    CoreError::Internal(format!(
        "what was learned could not be read or saved: {message}"
    ))
}

fn changed_meanwhile() -> CoreError {
    CoreError::Conflict("this lesson was changed meanwhile; look at it again".into())
}

fn who(owner: bool) -> &'static str {
    if owner { "owner" } else { "system" }
}

pub(super) async fn add_event(
    tx: &mut Transaction<'static, Sqlite>,
    item: LearnedId,
    step: &Step,
) -> CoreResult<()> {
    sqlx::query(
        "INSERT INTO learned_events (learned_id, at, actor, action, detail) VALUES (?,?,?,?,?)",
    )
    .bind(item.to_string())
    .bind(ts(aai_core::now()))
    .bind(who(step.by_owner))
    .bind(step.action.as_str())
    .bind(step.detail.to_string())
    .execute(&mut **tx)
    .await
    .map_err(internal)?;
    Ok(())
}

impl ImproveStore {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    // ----- recording ---------------------------------------------------------

    /// Record a failure once. Returns its id, or `None` if this decision was
    /// recorded before.
    pub(crate) async fn add_failure(&self, f: &NewFailure<'_>) -> CoreResult<Option<Uuid>> {
        let new = Uuid::now_v7();
        // Joined on the company, so a failure can only be about a task of
        // the employee's own company.
        let r = sqlx::query(
            "INSERT OR IGNORE INTO work_failures \
             (id, company_id, employee_id, task_id, run_id, decision_ref, rule, cause, signature, facts, at) \
             SELECT ?, e.company_id, e.id, t.id, ?, ?, ?, ?, ?, ?, ? \
             FROM employees e JOIN tasks t ON t.company_id = e.company_id WHERE e.id = ? AND t.id = ?",
        )
        .bind(new.to_string())
        .bind(f.run.map(|r| r.to_string()))
        .bind(f.decision_ref)
        .bind(f.diagnosis.rule.as_str())
        .bind(f.diagnosis.rule.cause().as_str())
        .bind(f.diagnosis.signature())
        .bind(serde_json::to_string(f.facts).map_err(internal)?)
        .bind(ts(aai_core::now()))
        .bind(f.employee.to_string())
        .bind(f.task.to_string())
        .execute(&self.pool)
        .await
        .map_err(internal)?;
        Ok((r.rows_affected() > 0).then_some(new))
    }

    /// The failure recorded for a decision led to this item.
    pub(crate) async fn link_failure(
        &self,
        task: TaskId,
        decision_ref: &str,
        item: LearnedId,
    ) -> CoreResult<()> {
        sqlx::query(
            "UPDATE work_failures SET learned_id = ? WHERE task_id = ? AND decision_ref = ?",
        )
        .bind(item.to_string())
        .bind(task.to_string())
        .bind(decision_ref)
        .execute(&self.pool)
        .await
        .map_err(internal)?;
        Ok(())
    }

    /// Create an item, or return the one its memory already has.
    pub(crate) async fn add_item(&self, n: &NewItem<'_>) -> CoreResult<(LearnedId, bool)> {
        let mut tx = begin_write(&self.pool).await.map_err(internal)?;
        if let Some(m) = n.memory {
            let known: Option<String> =
                sqlx::query_scalar("SELECT id FROM learned_items WHERE memory_id = ?")
                    .bind(m.to_string())
                    .fetch_optional(&mut *tx)
                    .await
                    .map_err(internal)?;
            if let Some(known) = known {
                return Ok((known.parse().map_err(internal)?, false));
            }
        }
        let new = Uuid::now_v7();
        let now = ts(aai_core::now());
        let r = sqlx::query(sqlx::AssertSqlSafe(format!(
            "INSERT INTO learned_items (id, company_id, employee_id, kind, rule, tool, signature, work_kind, \
             task_id, state, decided_by, memory_id, created_at, in_use_since, updated_at) \
             SELECT ?, e.company_id, e.id, ?, ?, ?, ?, {WORK_KIND}, t.id, ?, ?, ?, ?, ?, ? \
             FROM employees e JOIN tasks t ON t.company_id = e.company_id WHERE e.id = ? AND t.id = ?"
        )))
        .bind(new.to_string())
        .bind(n.kind.as_str())
        .bind(n.rule)
        .bind(n.tool)
        .bind(n.signature)
        .bind(if n.by_owner {
            LearnedState::Kept.as_str()
        } else {
            LearnedState::Trying.as_str()
        })
        .bind(who(n.by_owner))
        .bind(n.memory.map(|m| m.to_string()))
        .bind(&now)
        .bind(&now)
        .bind(&now)
        .bind(n.employee.to_string())
        .bind(n.task.to_string())
        .execute(&mut *tx)
        .await
        .map_err(internal)?;
        if r.rows_affected() == 0 {
            return Err(internal("the task is not of the employee's company"));
        }
        let learned = Step {
            by_owner: n.by_owner,
            action: LearnedAction::Learned,
            detail: json!({}),
        };
        add_event(&mut tx, new, &learned).await?;
        tx.commit().await.map_err(internal)?;
        Ok((new, true))
    }

    /// Give lessons recorded before this table existed their row, and one whose
    /// recording was cut short. A lesson of the last minute is left alone: its
    /// own row, with the full reason, may be about to be written.
    pub(crate) async fn adopt(&self, company: CompanyId) -> CoreResult<()> {
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "INSERT OR IGNORE INTO learned_items (id, company_id, employee_id, kind, rule, signature, work_kind, \
             task_id, state, decided_by, memory_id, created_at, in_use_since, updated_at) \
             SELECT m.id, e.company_id, e.id, 'lesson', \
                    CASE o.signal WHEN 'failure' THEN 'unknown' ELSE o.signal END, \
                    CASE WHEN o.signal = 'sent_back' THEN 'sent_back' END, \
                    COALESCE({WORK_KIND}, 'other'), t.id, 'trying', 'system', m.id, m.created_at, m.created_at, m.updated_at \
             FROM memories m \
             JOIN employees e ON e.id = m.scope_id AND e.company_id = ? \
             JOIN memory_lesson_occurrences o ON o.seq = \
                  (SELECT MIN(x.seq) FROM memory_lesson_occurrences x WHERE x.memory_id = m.id) \
             LEFT JOIN tasks t ON t.id = o.task_id AND t.company_id = e.company_id \
             WHERE m.kind = 'lesson' AND m.scope_level = 'employee' AND m.superseded_by IS NULL AND m.created_at < ? \
               AND NOT EXISTS (SELECT 1 FROM learned_items l WHERE l.memory_id = m.id)"
        )))
        .bind(company.to_string())
        .bind(ts(aai_core::now() - chrono::Duration::minutes(1)))
        .execute(&self.pool)
        .await
        .map_err(internal)?;
        Ok(())
    }

    /// A run was given these lessons.
    pub(crate) async fn note_given(
        &self,
        run: RunId,
        task: TaskId,
        memories: &[MemoryId],
    ) -> CoreResult<()> {
        let now = ts(aai_core::now());
        for m in memories {
            sqlx::query(
                "INSERT OR IGNORE INTO learned_uses (learned_id, run_id, task_id, at) \
                 SELECT id, ?, ?, ? FROM learned_items WHERE memory_id = ?",
            )
            .bind(run.to_string())
            .bind(task.to_string())
            .bind(&now)
            .bind(m.to_string())
            .execute(&self.pool)
            .await
            .map_err(internal)?;
        }
        Ok(())
    }

    // ----- changes -----------------------------------------------------------

    /// Add to the history without changing the item.
    pub(crate) async fn log(&self, item: LearnedId, step: &Step) -> CoreResult<()> {
        let mut tx = begin_write(&self.pool).await.map_err(internal)?;
        add_event(&mut tx, item, step).await?;
        tx.commit().await.map_err(internal)
    }

    /// Take an item out of use: its text moves here and its memory is deleted.
    pub(crate) async fn set_aside(
        &self,
        item: &LearnedItem,
        state: LearnedState,
        by_owner: bool,
        action: LearnedAction,
        measure: Option<Measure>,
    ) -> CoreResult<()> {
        let mut tx = begin_write(&self.pool).await.map_err(internal)?;
        let r = sqlx::query(
            "UPDATE learned_items SET state = ?, decided_by = ?, memory_id = NULL, kept_title = ?, kept_text = ?, updated_at = ? \
             WHERE id = ? AND state = ?",
        )
        .bind(state.as_str())
        .bind(who(by_owner))
        .bind(&item.title)
        .bind(&item.text)
        .bind(ts(aai_core::now()))
        .bind(item.id.to_string())
        .bind(item.state.as_str())
        .execute(&mut *tx)
        .await
        .map_err(internal)?;
        if r.rows_affected() == 0 {
            return Err(changed_meanwhile());
        }
        if let Some(m) = item.memory_id {
            sqlx::query("DELETE FROM memories WHERE id = ?")
                .bind(m.to_string())
                .execute(&mut *tx)
                .await
                .map_err(internal)?;
        }
        let step = Step {
            by_owner,
            action,
            detail: json!({
                "from": item.state, "by_owner": item.decided_by_owner, "measure": measure,
            }),
        };
        add_event(&mut tx, item.id, &step).await?;
        tx.commit().await.map_err(internal)
    }

    /// Change an item that is, and stays, in use, or put it back in use.
    pub(crate) async fn set_in_use(
        &self,
        item: &LearnedItem,
        to: &InUse,
        step: &Step,
    ) -> CoreResult<()> {
        let now = ts(aai_core::now());
        let mut tx = begin_write(&self.pool).await.map_err(internal)?;
        let r = sqlx::query(
            "UPDATE learned_items SET state = ?, decided_by = ?, memory_id = ?, kept_title = NULL, kept_text = NULL, \
             in_use_since = CASE WHEN ? THEN ? ELSE in_use_since END, updated_at = ? WHERE id = ? AND state = ?",
        )
        .bind(to.state.as_str())
        .bind(who(to.decided_by_owner))
        .bind(to.memory.map(|m| m.to_string()))
        .bind(to.restart_count)
        .bind(&now)
        .bind(&now)
        .bind(item.id.to_string())
        .bind(item.state.as_str())
        .execute(&mut *tx)
        .await
        .map_err(internal)?;
        if r.rows_affected() == 0 {
            return Err(changed_meanwhile());
        }
        add_event(&mut tx, item.id, step).await?;
        tx.commit().await.map_err(internal)
    }

    /// The text was changed in `memories`: mark it, and count from now on.
    pub(crate) async fn text_changed(
        &self,
        item: LearnedId,
        edited: bool,
        step: &Step,
    ) -> CoreResult<()> {
        let now = ts(aai_core::now());
        let mut tx = begin_write(&self.pool).await.map_err(internal)?;
        sqlx::query(
            "UPDATE learned_items SET edited = ?, in_use_since = ?, updated_at = ? WHERE id = ?",
        )
        .bind(edited)
        .bind(&now)
        .bind(&now)
        .bind(item.to_string())
        .execute(&mut *tx)
        .await
        .map_err(internal)?;
        add_event(&mut tx, item, step).await?;
        tx.commit().await.map_err(internal)
    }

    /// Erase everything learned about an employee, in use or not.
    pub(crate) async fn erase(&self, employee: EmployeeId) -> CoreResult<()> {
        for sql in [
            "DELETE FROM learned_items WHERE employee_id = ?",
            "DELETE FROM work_failures WHERE employee_id = ?",
        ] {
            sqlx::query(sql)
                .bind(employee.to_string())
                .execute(&self.pool)
                .await
                .map_err(internal)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::WORK_KIND;

    #[test]
    fn every_category_is_known_to_the_query() {
        for c in aai_tasks::TaskCategory::ALL {
            assert!(WORK_KIND.contains(&format!("'{}'", c.as_str())), "{c}");
        }
    }
}
