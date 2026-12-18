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
        let mut tx = self.pool.begin().await?;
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
        let mut tx = self.pool.begin().await?;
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
        let mut tx = self.pool.begin().await?;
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

    pub async fn get(&self, id: TaskId) -> Result<Option<Task>, StorageError> {
        let row = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {COLS} FROM tasks WHERE id=?"
        )))
        .bind(id.to_string())
        .fetch_optional(&self.pool)
        .await?;
        row.map(|r| from_row(&r)).transpose()
    }

    /// Matching tasks, oldest first. `overdue_only` is judged against the system clock.
    pub async fn list(&self, f: &TaskFilter) -> Result<Vec<Task>, StorageError> {
        self.list_at(f, aai_core::now()).await
    }

    /// Matching tasks, oldest first, with `overdue_only` judged against `now`.
    pub async fn list_at(
        &self,
        f: &TaskFilter,
        now: DateTime<Utc>,
    ) -> Result<Vec<Task>, StorageError> {
        self.list_where(f, now, None, None).await
    }

    async fn list_where(
        &self,
        f: &TaskFilter,
        now: DateTime<Utc>,
        after: Option<&TaskCursor>,
        limit: Option<u32>,
    ) -> Result<Vec<Task>, StorageError> {
        // The statement is assembled only from the constant fragments below;
        // every value travels as a bound parameter.
        let mut clauses: Vec<String> = Vec::new();
        let mut binds: Vec<String> = Vec::new();
        let mut eq = |column: &'static str, value: Option<String>| {
            if let Some(v) = value {
                clauses.push(format!("{column} = ?"));
                binds.push(v);
            }
        };
        eq("company_id", f.company.map(|x| x.to_string()));
        eq("project_id", f.project.map(|x| x.to_string()));
        eq("assignee_id", f.assignee.map(|x| x.to_string()));
        eq("department_id", f.department.map(|x| x.to_string()));
        eq("parent_id", f.parent.map(|x| x.to_string()));
        eq("milestone_id", f.milestone.map(|x| x.to_string()));
        eq(
            "responsible_manager_id",
            f.responsible_manager.map(|x| x.to_string()),
        );
        if f.unassigned_only {
            clauses.push("assignee_id IS NULL".to_string());
        }
        if f.top_level_only {
            clauses.push("parent_id IS NULL".to_string());
        }
        if f.no_milestone {
            clauses.push("milestone_id IS NULL".to_string());
        }
        let mut any_of = |column: &'static str, values: Vec<&'static str>| {
            if !values.is_empty() {
                clauses.push(format!(
                    "{column} IN ({})",
                    vec!["?"; values.len()].join(",")
                ));
                binds.extend(values.into_iter().map(str::to_string));
            }
        };
        any_of("status", f.statuses.iter().map(|s| s.as_str()).collect());
        any_of(
            "priority",
            f.priorities.iter().map(|p| p.as_str()).collect(),
        );
        any_of(
            "category",
            f.categories.iter().map(|c| c.as_str()).collect(),
        );
        if f.overdue_only {
            clauses.push(
                "deadline IS NOT NULL AND deadline < ? AND status NOT IN ('completed','cancelled')"
                    .to_string(),
            );
            binds.push(ts(now));
        }
        if let Some(text) = f.text.as_deref().map(str::trim).filter(|t| !t.is_empty()) {
            clauses
                .push("(title LIKE ? ESCAPE '\\' OR description LIKE ? ESCAPE '\\')".to_string());
            let pattern = like_pattern(text);
            binds.push(pattern.clone());
            binds.push(pattern);
        }
        match f.has_blockers {
            Some(true) => clauses.push(OPEN_BLOCKER_EXISTS.to_string()),
            Some(false) => clauses.push(format!("NOT {OPEN_BLOCKER_EXISTS}")),
            None => {}
        }
        if let Some(c) = after {
            clauses.push("(created_at > ? OR (created_at = ? AND id > ?))".to_string());
            binds.push(ts(c.created_at));
            binds.push(ts(c.created_at));
            binds.push(c.id.to_string());
        }
        let filter = if clauses.is_empty() {
            String::new()
        } else {
            format!(" WHERE {}", clauses.join(" AND "))
        };
        let page = if limit.is_some() { " LIMIT ?" } else { "" };
        let sql = format!("SELECT {COLS} FROM tasks{filter} ORDER BY created_at, id{page}");
        let mut q = sqlx::query(sqlx::AssertSqlSafe(sql));
        for b in binds {
            q = q.bind(b);
        }
        if let Some(n) = limit {
            q = q.bind(i64::from(n));
        }
        let rows = q.fetch_all(&self.pool).await?;
        rows.iter().map(from_row).collect()
    }

    /// One page of matching tasks, oldest first, starting after `after`
    /// (the `(created_at, id)` of the previous page's last task). Same
    /// filtering as [`Self::list_at`]; `limit` is clamped to 1..=1000.
    pub async fn list_page_at(
        &self,
        f: &TaskFilter,
        now: DateTime<Utc>,
        after: Option<&TaskCursor>,
        limit: u32,
    ) -> Result<Vec<Task>, StorageError> {
        self.list_where(f, now, after, Some(limit.clamp(1, MAX_PAGE)))
            .await
    }

    /// Open-work count per assignee in a company: tasks whose status is
    /// active (Assigned, InProgress, Reviewing, Testing), counted in SQL.
    pub async fn active_workload(
        &self,
        company: CompanyId,
    ) -> Result<Vec<(EmployeeId, u32)>, StorageError> {
        let active: Vec<&'static str> = TaskStatus::ALL
            .into_iter()
            .filter(|s| s.is_active())
            .map(TaskStatus::as_str)
            .collect();
        // Placeholders only; the statuses are bound.
        let sql = format!(
            "SELECT assignee_id, COUNT(*) AS n FROM tasks \
             WHERE company_id = ? AND status IN ({}) AND assignee_id IS NOT NULL \
             GROUP BY assignee_id",
            vec!["?"; active.len()].join(",")
        );
        let mut q = sqlx::query(sqlx::AssertSqlSafe(sql)).bind(company.to_string());
        for s in active {
            q = q.bind(s);
        }
        q.fetch_all(&self.pool)
            .await?
            .iter()
            .map(|r| {
                let n: i64 = r.get("n");
                Ok((
                    parse_id(r.get("assignee_id"), "employee")?,
                    u32::try_from(n).unwrap_or(u32::MAX),
                ))
            })
            .collect()
    }

    /// Every task below `root` (children, grandchildren, ...) in `company`,
    /// oldest first. Walks `parent_id` through its index instead of loading
    /// the whole company.
    pub async fn descendants(
        &self,
        root: TaskId,
        company: CompanyId,
    ) -> Result<Vec<Task>, StorageError> {
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            // `+company_id`: a filter, not an index choice; each step must
            // follow idx_tasks_parent rather than walk the company.
            "WITH RECURSIVE below(id) AS ( \
                 SELECT id FROM tasks WHERE parent_id = ?1 AND +company_id = ?2 \
                 UNION SELECT t.id FROM tasks t JOIN below b ON t.parent_id = b.id WHERE +t.company_id = ?2) \
             SELECT {COLS} FROM tasks WHERE id IN (SELECT id FROM below) ORDER BY created_at, id"
        )))
        .bind(root.to_string())
        .bind(company.to_string())
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(from_row).collect()
    }

    /// The company's tasks attached to any milestone, oldest first.
    pub async fn with_any_milestone(&self, company: CompanyId) -> Result<Vec<Task>, StorageError> {
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {COLS} FROM tasks WHERE company_id = ? AND milestone_id IS NOT NULL \
             ORDER BY created_at, id"
        )))
        .bind(company.to_string())
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(from_row).collect()
    }

    /// `(started_at, active_micros)` of the company's tasks that have a
    /// transition to Completed recorded in `[from, to)`.
    pub async fn completion_timing(
        &self,
        company: CompanyId,
        from: DateTime<Utc>,
        to: DateTime<Utc>,
    ) -> Result<Vec<(TaskId, Option<DateTime<Utc>>, i64)>, StorageError> {
        let rows = sqlx::query(
            "SELECT id, started_at, active_micros FROM tasks WHERE company_id = ?1 AND id IN ( \
                 SELECT task_id FROM task_status_history \
                 WHERE company_id = ?1 AND at >= ?2 AND at < ?3 AND to_status = 'completed')",
        )
        .bind(company.to_string())
        .bind(ts(from))
        .bind(ts(to))
        .fetch_all(&self.pool)
        .await?;
        rows.iter()
            .map(|r| {
                Ok((
                    parse_id(r.get("id"), "task")?,
                    opt_ts(r, "started_at")?,
                    r.get("active_micros"),
                ))
            })
            .collect()
    }

    /// The highest rank in the company (0 when it has no tasks).
    pub async fn max_rank(&self, company: CompanyId) -> Result<i64, StorageError> {
        let (max,): (i64,) =
            sqlx::query_as("SELECT COALESCE(MAX(rank), 0) FROM tasks WHERE company_id = ?")
                .bind(company.to_string())
                .fetch_one(&self.pool)
                .await?;
        Ok(max)
    }

    /// The lowest rank in the company (0 when it has no tasks).
    pub async fn min_rank(&self, company: CompanyId) -> Result<i64, StorageError> {
        let (min,): (i64,) =
            sqlx::query_as("SELECT COALESCE(MIN(rank), 0) FROM tasks WHERE company_id = ?")
                .bind(company.to_string())
                .fetch_one(&self.pool)
                .await?;
        Ok(min)
    }

    /// The closest rank below (`below = true`) or above `rank` among the
    /// company's other tasks.
    pub async fn neighbour_rank(
        &self,
        company: CompanyId,
        rank: i64,
        below: bool,
        excluding: TaskId,
    ) -> Result<Option<i64>, StorageError> {
        let sql = if below {
            "SELECT MAX(rank) FROM tasks WHERE company_id = ? AND rank < ? AND id <> ?"
        } else {
            "SELECT MIN(rank) FROM tasks WHERE company_id = ? AND rank > ? AND id <> ?"
        };
        let (found,): (Option<i64>,) = sqlx::query_as(sql)
            .bind(company.to_string())
            .bind(rank)
            .bind(excluding.to_string())
            .fetch_one(&self.pool)
            .await?;
        Ok(found)
    }

    /// Whether two tasks of the company share a rank (possible only for rows
    /// that predate ranking), which would make "between" ambiguous.
    pub async fn has_rank_ties(&self, company: CompanyId) -> Result<bool, StorageError> {
        let (ties,): (i64,) = sqlx::query_as(
            "SELECT COUNT(*) - COUNT(DISTINCT rank) FROM tasks WHERE company_id = ?",
        )
        .bind(company.to_string())
        .fetch_one(&self.pool)
        .await?;
        Ok(ties > 0)
    }

    /// Respace the company's ranks to multiples of [`RANK_STEP`], keeping the order.
    ///
    /// One `UPDATE ... FROM` statement: it reads the order and writes every
    /// rank under a single write lock, so there is no read-then-write
    /// transaction to upgrade (and lose to another writer) and no
    /// statement per task.
    pub async fn renumber_ranks(&self, company: CompanyId) -> Result<(), StorageError> {
        sqlx::query(
            "UPDATE tasks SET rank = ordered.n * ?2 \
             FROM (SELECT id, ROW_NUMBER() OVER (ORDER BY rank, created_at, id) AS n \
                   FROM tasks WHERE company_id = ?1) AS ordered \
             WHERE tasks.id = ordered.id",
        )
        .bind(company.to_string())
        .bind(RANK_STEP)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Set one task's rank. Returns whether the task existed.
    pub async fn set_rank(&self, task: TaskId, rank: i64) -> Result<bool, StorageError> {
        let r = sqlx::query("UPDATE tasks SET rank = ? WHERE id = ?")
            .bind(rank)
            .bind(task.to_string())
            .execute(&self.pool)
            .await?;
        Ok(r.rows_affected() > 0)
    }

    /// Detach every task from a custom board column (before it is deleted or remapped).
    pub async fn clear_custom_status(
        &self,
        custom: crate::ids::CustomStatusId,
    ) -> Result<u64, StorageError> {
        let r = sqlx::query("UPDATE tasks SET custom_status_id = NULL WHERE custom_status_id = ?")
            .bind(custom.to_string())
            .execute(&self.pool)
            .await?;
        Ok(r.rows_affected())
    }
}

async fn update_on(conn: &mut SqliteConnection, t: &Task) -> Result<bool, StorageError> {
    let r = sqlx::query(
        "UPDATE tasks SET project_id=?, department_id=?, assignee_id=?, title=?, description=?, priority=?, status=?,
         status_reason=?, spec=?, result=?, deadline=?, updated_at=?, completed_at=?,
         milestone_id=?, category=?, phase=?, custom_status_id=?, responsible_manager_id=?, progress_note=?,
         started_at=?, status_changed_at=?, active_micros=?, rank=?, pause=? WHERE id=?",
    )
    .bind(t.project.map(|x| x.to_string()))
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
    .bind(t.id.to_string())
    .execute(&mut *conn)
    .await?;
    Ok(r.rows_affected() > 0)
}

fn opt_ts(r: &sqlx::sqlite::SqliteRow, col: &str) -> Result<Option<DateTime<Utc>>, StorageError> {
    r.get::<Option<String>, _>(col)
        .map(|s| parse_ts(&s))
        .transpose()
}

fn opt_json<T: serde::de::DeserializeOwned>(
    r: &sqlx::sqlite::SqliteRow,
    col: &str,
) -> Result<Option<T>, StorageError> {
    Ok(r.get::<Option<String>, _>(col)
        .map(|s| serde_json::from_str(&s))
        .transpose()?)
}

fn from_row(r: &sqlx::sqlite::SqliteRow) -> Result<Task, StorageError> {
    Ok(Task {
        id: parse_id(r.get("id"), "task")?,
        company: parse_id(r.get("company_id"), "company")?,
        project: parse_opt_id(r.get("project_id"), "project")?,
        parent: parse_opt_id(r.get("parent_id"), "task")?,
        department: parse_opt_id(r.get("department_id"), "department")?,
        assignee: parse_opt_id(r.get("assignee_id"), "employee")?,
        title: r.get("title"),
        description: r.get("description"),
        priority: parse_enum(r.get("priority"))?,
        status: parse_enum(r.get("status"))?,
        status_reason: opt_json(r, "status_reason")?,
        spec: serde_json::from_str(r.get("spec"))?,
        result: opt_json(r, "result")?,
        deadline: opt_ts(r, "deadline")?,
        created_at: parse_ts(r.get("created_at"))?,
        updated_at: parse_ts(r.get("updated_at"))?,
        completed_at: opt_ts(r, "completed_at")?,
        milestone: parse_opt_id(r.get("milestone_id"), "milestone")?,
        category: parse_enum(r.get("category"))?,
        phase: r.get("phase"),
        custom_status: parse_opt_id(r.get("custom_status_id"), "custom status")?,
        responsible_manager: parse_opt_id(r.get("responsible_manager_id"), "employee")?,
        progress_note: opt_json(r, "progress_note")?,
        started_at: opt_ts(r, "started_at")?,
        status_changed_at: opt_ts(r, "status_changed_at")?,
        active_micros: r.get("active_micros"),
        rank: r.get("rank"),
        pause: opt_json(r, "pause")?,
    })
}
