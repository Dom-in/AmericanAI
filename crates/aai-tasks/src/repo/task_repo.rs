use super::history_repo::insert_history;
use super::{parse_enum, parse_id, parse_opt_id};
use crate::history::NewHistoryEntry;
use crate::ids::MilestoneId;
use crate::model::{Task, TaskCategory};
use crate::status::{Priority, TaskStatus};
use aai_core::id::{CompanyId, DepartmentId, EmployeeId, ProjectId, TaskId};
use aai_storage::{StorageError, parse_ts, ts};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::{Row, SqliteConnection, SqlitePool};

mod query;
mod ranks;
mod rows;
use rows::*;

#[derive(Clone)]
pub struct TaskRepo {
    pool: SqlitePool,
}

/// Criteria for listing tasks. Every set field narrows the result; the default matches everything.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TaskFilter {
    pub company: Option<CompanyId>,
    pub project: Option<ProjectId>,
    /// Match any of these statuses. Empty means any status.
    pub statuses: Vec<TaskStatus>,
    pub assignee: Option<EmployeeId>,
    /// Only tasks nobody owns. Contradicts `assignee` (yielding nothing) if both are set.
    pub unassigned_only: bool,
    pub department: Option<DepartmentId>,
    /// Direct subtasks of this task.
    pub parent: Option<TaskId>,
    /// Only tasks without a parent.
    pub top_level_only: bool,
    /// Match any of these priorities. Empty means any priority.
    pub priorities: Vec<Priority>,
    /// Tasks attached to this milestone.
    pub milestone: Option<MilestoneId>,
    /// Only tasks attached to no milestone.
    pub no_milestone: bool,
    /// Match any of these categories. Empty means any category.
    pub categories: Vec<TaskCategory>,
    /// Only unfinished tasks past their deadline.
    pub overdue_only: bool,
    /// Case-insensitive substring of the title or description. Any text is
    /// safe: it is matched literally, never interpreted as a pattern.
    pub text: Option<String>,
    pub responsible_manager: Option<EmployeeId>,
    /// `Some(true)`: only tasks with at least one incomplete dependency that
    /// has not been overridden. `Some(false)`: only tasks without one.
    pub has_blockers: Option<bool>,
}

impl TaskFilter {
    pub fn company(company: CompanyId) -> Self {
        Self {
            company: Some(company),
            ..Default::default()
        }
    }

    pub fn project(project: ProjectId) -> Self {
        Self {
            project: Some(project),
            ..Default::default()
        }
    }

    pub fn with_status(mut self, status: TaskStatus) -> Self {
        self.statuses.push(status);
        self
    }

    pub fn with_assignee(mut self, assignee: EmployeeId) -> Self {
        self.assignee = Some(assignee);
        self
    }

    pub fn with_department(mut self, department: DepartmentId) -> Self {
        self.department = Some(department);
        self
    }

    pub fn with_parent(mut self, parent: TaskId) -> Self {
        self.parent = Some(parent);
        self
    }

    pub fn unassigned(mut self) -> Self {
        self.unassigned_only = true;
        self
    }

    pub fn top_level(mut self) -> Self {
        self.top_level_only = true;
        self
    }

    pub fn with_priority(mut self, priority: Priority) -> Self {
        self.priorities.push(priority);
        self
    }

    pub fn with_milestone(mut self, milestone: MilestoneId) -> Self {
        self.milestone = Some(milestone);
        self
    }

    pub fn without_milestone(mut self) -> Self {
        self.no_milestone = true;
        self
    }

    pub fn with_category(mut self, category: TaskCategory) -> Self {
        self.categories.push(category);
        self
    }

    pub fn overdue(mut self) -> Self {
        self.overdue_only = true;
        self
    }

    pub fn with_text(mut self, text: impl Into<String>) -> Self {
        self.text = Some(text.into());
        self
    }

    pub fn with_responsible_manager(mut self, manager: EmployeeId) -> Self {
        self.responsible_manager = Some(manager);
        self
    }

    pub fn with_blockers(mut self, has_blockers: bool) -> Self {
        self.has_blockers = Some(has_blockers);
        self
    }
}

/// Where a page of the oldest-first task listing resumes: the
/// `(created_at, id)` of the last task already shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskCursor {
    pub created_at: DateTime<Utc>,
    pub id: TaskId,
}

impl TaskCursor {
    /// The cursor that continues after `task`.
    pub fn after(task: &Task) -> Self {
        Self {
            created_at: task.created_at,
            id: task.id,
        }
    }
}

/// Largest page [`TaskRepo::list_page_at`] returns.
pub const MAX_PAGE: u32 = 1000;

/// Escape a user string for use inside a `LIKE ... ESCAPE '\'` pattern.
pub(crate) fn like_pattern(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('%');
    for c in text.chars() {
        if matches!(c, '%' | '_' | '\\') {
            out.push('\\');
        }
        out.push(c);
    }
    out.push('%');
    out
}

/// A dependency of `tasks` that is neither completed nor overridden.
pub(crate) const OPEN_BLOCKER_EXISTS: &str = "EXISTS (SELECT 1 FROM task_dependencies d \
     JOIN tasks dt ON dt.id = d.depends_on_id \
     WHERE d.task_id = tasks.id AND dt.status <> 'completed' \
       AND NOT EXISTS (SELECT 1 FROM task_dependency_overrides o \
                       WHERE o.task_id = d.task_id AND o.depends_on_id = d.depends_on_id))";

const COLS: &str = "id, company_id, project_id, parent_id, department_id, assignee_id, title, description, priority, status, \
                    status_reason, spec, result, deadline, created_at, updated_at, completed_at, \
                    milestone_id, category, phase, custom_status_id, responsible_manager_id, progress_note, \
                    started_at, status_changed_at, active_micros, rank, pause";

/// Gap between neighbouring ranks, leaving room to insert between them.
pub(crate) const RANK_STEP: i64 = 1024;

fn json_opt<T: Serialize>(v: Option<&T>) -> Result<Option<String>, StorageError> {
    Ok(v.map(serde_json::to_string).transpose()?)
}

impl TaskRepo {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    /// Insert a task together with its dependency edges and the history
    /// entry recording its initial status, atomically.
    pub async fn insert(
        &self,
        t: &Task,
        dependencies: &[TaskId],
        created: &NewHistoryEntry,
    ) -> Result<(), StorageError> {
        let mut tx = aai_storage::begin_write(&self.pool).await?;
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "INSERT INTO tasks ({COLS}) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)"
        )))
        .bind(t.id.to_string())
        .bind(t.company.to_string())
        .bind(t.project.map(|x| x.to_string()))
        .bind(t.parent.map(|x| x.to_string()))
        .bind(t.department.map(|x| x.to_string()))
        .bind(t.assignee.map(|x| x.to_string()))
        .bind(&t.title)
        .bind(&t.description)
        .bind(t.priority.as_str())
        .bind(t.status.as_str())
        .bind(json_opt(t.status_reason.as_ref())?)
        .bind(serde_json::to_string(&t.spec)?)
        .bind(json_opt(t.result.as_ref())?)
        .bind(t.deadline.map(ts))
        .bind(ts(t.created_at))
        .bind(ts(t.updated_at))
        .bind(t.completed_at.map(ts))
        .bind(t.milestone.map(|x| x.to_string()))
        .bind(t.category.as_str())
        .bind(&t.phase)
        .bind(t.custom_status.map(|x| x.to_string()))
        .bind(t.responsible_manager.map(|x| x.to_string()))
        .bind(json_opt(t.progress_note.as_ref())?)
        .bind(t.started_at.map(ts))
        .bind(t.status_changed_at.map(ts))
        .bind(t.active_micros)
        .bind(t.rank)
        .bind(json_opt(t.pause.as_ref())?)
        .execute(&mut *tx)
        .await?;
        for dep in dependencies {
            sqlx::query("INSERT INTO task_dependencies (task_id, depends_on_id) VALUES (?, ?)")
                .bind(t.id.to_string())
                .bind(dep.to_string())
                .execute(&mut *tx)
                .await?;
        }
        insert_history(&mut tx, created).await?;
        tx.commit().await?;
        Ok(())
    }

    /// Persist every mutable field. Company and parent never change. Returns whether the task existed.
    pub async fn update(&self, t: &Task) -> Result<bool, StorageError> {
        let mut conn = self.pool.acquire().await?;
        update_on(&mut conn, t).await
    }

    /// Persist a task whose status changed together with the history entry
    /// for that change, atomically. Returns whether the task existed (nothing
    /// is recorded if it did not).
    pub async fn update_with_history(
        &self,
        t: &Task,
        entry: &NewHistoryEntry,
    ) -> Result<bool, StorageError> {
        let mut tx = aai_storage::begin_write(&self.pool).await?;
        if !update_on(&mut tx, t).await? {
            return Ok(false);
        }
        insert_history(&mut tx, entry).await?;
        tx.commit().await?;
        Ok(true)
    }

    /// Atomically take a startable task and start it: one compare-and-set
    /// `UPDATE` that succeeds only if the task is still Ready and unowned, or
    /// Assigned to this very employee, and has no open blocker. The history
    /// entry is written in the same transaction. Returns the status the task
    /// was claimed from, or `None` if the claim lost (nothing changed).
    pub async fn try_claim(
        &self,
        task: TaskId,
        company: CompanyId,
        employee: EmployeeId,
        at: DateTime<Utc>,
        actor: crate::actor::Actor,
    ) -> Result<Option<TaskStatus>, StorageError> {
        self.try_claim_with_origin(task, company, employee, at, actor, None)
            .await
    }

    /// [`Self::try_claim`], recording `origin` in the history entry.
    pub async fn try_claim_with_origin(
        &self,
        task: TaskId,
        company: CompanyId,
        employee: EmployeeId,
        at: DateTime<Utc>,
        actor: crate::actor::Actor,
        origin: Option<&crate::actor::Origin>,
    ) -> Result<Option<TaskStatus>, StorageError> {
        let mut tx = aai_storage::begin_write(&self.pool).await?;
        let mut claimed_from = None;
        for (from, guard) in [
            (
                TaskStatus::Ready,
                "status = 'ready' AND assignee_id IS NULL",
            ),
            (
                TaskStatus::Assigned,
                "status = 'assigned' AND assignee_id = ?1",
            ),
        ] {
            // Assembled from the constant fragments above only.
            let sql = format!(
                "UPDATE tasks SET assignee_id = ?1, status = 'in_progress', status_reason = NULL, \
                 updated_at = ?2, status_changed_at = ?2, started_at = COALESCE(started_at, ?2), \
                 phase = NULL, custom_status_id = NULL \
                 WHERE id = ?3 AND {guard} AND NOT {OPEN_BLOCKER_EXISTS}"
            );
            let r = sqlx::query(sqlx::AssertSqlSafe(sql))
                .bind(employee.to_string())
                .bind(ts(at))
                .bind(task.to_string())
                .execute(&mut *tx)
                .await?;
            if r.rows_affected() == 1 {
                claimed_from = Some(from);
                break;
            }
        }
        let Some(from) = claimed_from else {
            tx.rollback().await?;
            return Ok(None);
        };
        insert_history(
            &mut tx,
            &NewHistoryEntry {
                task,
                company,
                from: Some(from),
                to: TaskStatus::InProgress,
                at,
                actor,
                reason: None,
                cause: "claimed",
                failure_category: None,
                origin: origin.cloned(),
            },
        )
        .await?;
        tx.commit().await?;
        Ok(Some(from))
    }
}
