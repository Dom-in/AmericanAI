//! Passing a lesson on to colleagues: to whom it could be useful, and the
//! copy each of them gets when the owner says so.
//!
//! Only a lesson that is kept (it helped, or the owner keeps it) is offered,
//! and only to colleagues in the same company with the same job title or work
//! in the same project. A copy is a lesson like any other: it is tried,
//! measured on that colleague's own work, and forgotten on its own.

use super::model::{LearnedAction, LearnedId, LearnedState};
use super::store::{ImproveStore, Step, add_event, internal};
use crate::learning::{LessonRecorder, require_owner};
use aai_core::id::{CompanyId, EmployeeId};
use aai_core::{CoreError, CoreResult};
use aai_memory::{LessonOutcome, LessonReviewer, LessonSignal, MemoryId, NewLesson};
use aai_storage::{begin_write, ts};
use aai_tasks::Actor;
use serde::Serialize;
use serde_json::json;
use sqlx::Row;
use std::collections::HashMap;
use uuid::Uuid;

/// A colleague a lesson can be offered to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ShareTarget {
    pub employee_id: EmployeeId,
    pub name: String,
    pub title: String,
    /// The same job title as the employee who learned it.
    pub same_role: bool,
    /// Has work in the project the lesson comes from.
    pub same_project: bool,
}

impl LessonRecorder {
    /// Give a lesson to these colleagues as well.
    pub async fn share_learned(
        &self,
        by: Actor,
        item: LearnedId,
        with: &[EmployeeId],
    ) -> CoreResult<()> {
        require_owner(by, "pass a lesson on")?;
        if with.is_empty() {
            return Err(CoreError::Invalid(
                "choose at least one colleague to pass the lesson on to".into(),
            ));
        }
        let item = self.improve.item(item).await?;
        if item.state != LearnedState::Kept {
            return Err(CoreError::Conflict(
                "only a lesson that is kept can be passed on".into(),
            ));
        }
        // Checked again here: the page may be old.
        let mut offered = self.improve.share_targets(item.company_id).await?;
        let offered = offered.remove(&item.id).unwrap_or_default();
        if let Some(e) = with
            .iter()
            .find(|e| !offered.iter().any(|t| t.employee_id == **e))
        {
            return Err(CoreError::Conflict(format!(
                "this lesson cannot be passed on to employee {e}; look at the page again"
            )));
        }
        let mut given = Vec::new();
        for employee in with {
            if given.contains(employee) {
                continue;
            }
            let record = self
                .record(NewLesson {
                    employee: *employee,
                    signal: LessonSignal::parse(&item.rule).unwrap_or(LessonSignal::Failure),
                    title: item.title.clone(),
                    content: item.text.clone(),
                    task: None,
                    decision_ref: None,
                    reviewer: LessonReviewer::Owner,
                    note: None,
                    importance: self.config().failure_importance,
                    tags: vec!["shared".into()],
                })
                .await?;
            // The same words are known to them already: nothing to add.
            if record.outcome == LessonOutcome::Created {
                self.improve
                    .add_shared(item.id, *employee, record.lesson.memory.id)
                    .await?;
            }
            given.push(*employee);
        }
        self.improve
            .log(
                item.id,
                &Step::owner(LearnedAction::Shared, json!({ "with": given })),
            )
            .await
    }
}

impl ImproveStore {
    /// For every kept lesson of the company, who else could use it. Someone
    /// who has it, had it, or learned about the same problem is left out.
    pub(crate) async fn share_targets(
        &self,
        company: CompanyId,
    ) -> CoreResult<HashMap<LearnedId, Vec<ShareTarget>>> {
        let rows = sqlx::query(
            "SELECT * FROM (SELECT l.id AS learned_id, e.id AS employee_id, e.name, e.title, \
                    lower(trim(e.title)) = lower(trim(o.title)) AS same_role, \
                    EXISTS (SELECT 1 FROM tasks x JOIN tasks t ON t.id = l.task_id \
                             WHERE x.assignee_id = e.id AND x.project_id = t.project_id) AS same_project \
             FROM learned_items l JOIN employees o ON o.id = l.employee_id \
             JOIN employees e ON e.company_id = l.company_id AND e.id <> l.employee_id \
             WHERE l.company_id = ?1 AND l.kind = 'lesson' AND l.state = 'kept' \
               AND e.status NOT IN ('retired', 'suspended') \
               AND NOT EXISTS (SELECT 1 FROM employee_learning_settings s \
                                WHERE s.employee_id = e.id AND s.enabled = 0) \
               AND NOT EXISTS (SELECT 1 FROM learned_items c WHERE c.employee_id = e.id AND \
                       (c.shared_from = l.id OR c.id = l.shared_from OR c.shared_from = l.shared_from \
                        OR (l.signature <> 'sent_back' AND c.signature = l.signature)))) \
             WHERE same_role OR same_project ORDER BY name, employee_id",
        )
        .bind(company.to_string())
        .fetch_all(&self.pool)
        .await
        .map_err(internal)?;
        let mut out: HashMap<LearnedId, Vec<ShareTarget>> = HashMap::new();
        for r in &rows {
            let get = |c: &str| r.try_get::<String, _>(c).map_err(internal);
            out.entry(get("learned_id")?.parse().map_err(internal)?)
                .or_default()
                .push(ShareTarget {
                    employee_id: get("employee_id")?
                        .parse::<Uuid>()
                        .map_err(internal)?
                        .into(),
                    name: get("name")?,
                    title: get("title")?,
                    same_role: r.try_get("same_role").map_err(internal)?,
                    same_project: r.try_get("same_project").map_err(internal)?,
                });
        }
        Ok(out)
    }

    /// The copy a colleague of the same company got.
    async fn add_shared(
        &self,
        from: LearnedId,
        employee: EmployeeId,
        memory: MemoryId,
    ) -> CoreResult<()> {
        let new = Uuid::now_v7();
        let now = ts(aai_core::now());
        let mut tx = begin_write(&self.pool).await.map_err(internal)?;
        let r = sqlx::query(
            "INSERT INTO learned_items (id, company_id, employee_id, kind, rule, tool, signature, work_kind, \
             shared_from, state, decided_by, edited, memory_id, created_at, in_use_since, updated_at) \
             SELECT ?, e.company_id, e.id, l.kind, l.rule, l.tool, l.signature, l.work_kind, \
                    l.id, 'trying', 'system', l.edited, ?, ?, ?, ? \
             FROM learned_items l JOIN employees e ON e.company_id = l.company_id WHERE l.id = ? AND e.id = ?",
        )
        .bind(new.to_string())
        .bind(memory.to_string())
        .bind(&now)
        .bind(&now)
        .bind(&now)
        .bind(from.to_string())
        .bind(employee.to_string())
        .execute(&mut *tx)
        .await
        .map_err(internal)?;
        if r.rows_affected() == 0 {
            return Err(internal("the colleague is not of the lesson's company"));
        }
        add_event(
            &mut tx,
            new,
            &Step::owner(LearnedAction::Shared, json!({ "from": from })),
        )
        .await?;
        tx.commit().await.map_err(internal)
    }
}
