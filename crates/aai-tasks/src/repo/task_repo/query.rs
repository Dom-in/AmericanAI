//! Reading tasks: by id, by filter, by page, and workload and timing figures.

use super::*;
use std::collections::HashMap;

impl TaskRepo {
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

    pub(super) async fn list_where(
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

    /// Tasks per status across companies, read from the status index alone.
    pub async fn status_counts(&self) -> Result<HashMap<TaskStatus, usize>, StorageError> {
        let rows: Vec<(String, i64)> =
            sqlx::query_as("SELECT status, COUNT(*) FROM tasks GROUP BY status")
                .fetch_all(&self.pool)
                .await?;
        rows.into_iter()
            .map(|(status, n)| Ok((parse_enum(&status)?, usize::try_from(n).unwrap_or(0))))
            .collect()
    }

    /// Id and title of every task of a company, without the rest of the row.
    pub async fn titles(&self, company: CompanyId) -> Result<Vec<(TaskId, String)>, StorageError> {
        let rows: Vec<(String, String)> =
            sqlx::query_as("SELECT id, title FROM tasks WHERE company_id = ?")
                .bind(company.to_string())
                .fetch_all(&self.pool)
                .await?;
        rows.into_iter()
            .map(|(id, title)| Ok((parse_id(&id, "task")?, title)))
            .collect()
    }

    /// Completed tasks by recorded completion time, newest first.
    pub async fn completed_since(&self, since: DateTime<Utc>) -> Result<Vec<Task>, StorageError> {
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            // `+status`: a filter, not an index choice; walk completed_at so
            // that only the period asked for is read.
            "SELECT {COLS} FROM tasks WHERE completed_at >= ? AND +status = 'completed' \
             ORDER BY completed_at DESC, id"
        )))
        .bind(ts(since))
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(from_row).collect()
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
}
