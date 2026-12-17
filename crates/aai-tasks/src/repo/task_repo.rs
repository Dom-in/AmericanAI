use super::{parse_enum, parse_id, parse_opt_id};
use crate::model::Task;
use crate::status::TaskStatus;
use aai_core::id::{CompanyId, DepartmentId, EmployeeId, ProjectId, TaskId};
use aai_storage::{StorageError, parse_ts, ts};
use sqlx::{Row, SqlitePool};

#[derive(Clone)]
pub struct TaskRepo {
    pool: SqlitePool,
}

/// Criteria for listing tasks. Every set field narrows the result; the default matches everything.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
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
}

const COLS: &str = "id, company_id, project_id, parent_id, department_id, assignee_id, title, description, priority, status, \
                    status_reason, spec, result, deadline, created_at, updated_at, completed_at";

impl TaskRepo {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    /// Insert a task together with its dependency edges, atomically.
    pub async fn insert(&self, t: &Task, dependencies: &[TaskId]) -> Result<(), StorageError> {
        let mut tx = self.pool.begin().await?;
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "INSERT INTO tasks ({COLS}) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)"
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
        .bind(
            t.status_reason
                .as_ref()
                .map(serde_json::to_string)
                .transpose()?,
        )
        .bind(serde_json::to_string(&t.spec)?)
        .bind(t.result.as_ref().map(serde_json::to_string).transpose()?)
        .bind(t.deadline.map(ts))
        .bind(ts(t.created_at))
        .bind(ts(t.updated_at))
        .bind(t.completed_at.map(ts))
        .execute(&mut *tx)
        .await?;
        for dep in dependencies {
            sqlx::query("INSERT INTO task_dependencies (task_id, depends_on_id) VALUES (?, ?)")
                .bind(t.id.to_string())
                .bind(dep.to_string())
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    /// Persist every mutable field. Company and parent never change. Returns whether the task existed.
    pub async fn update(&self, t: &Task) -> Result<bool, StorageError> {
        let r = sqlx::query(
            "UPDATE tasks SET project_id=?, department_id=?, assignee_id=?, title=?, description=?, priority=?, status=?,
             status_reason=?, spec=?, result=?, deadline=?, updated_at=?, completed_at=? WHERE id=?",
        )
        .bind(t.project.map(|x| x.to_string()))
        .bind(t.department.map(|x| x.to_string()))
        .bind(t.assignee.map(|x| x.to_string()))
        .bind(&t.title)
        .bind(&t.description)
        .bind(t.priority.as_str())
        .bind(t.status.as_str())
        .bind(t.status_reason.as_ref().map(serde_json::to_string).transpose()?)
        .bind(serde_json::to_string(&t.spec)?)
        .bind(t.result.as_ref().map(serde_json::to_string).transpose()?)
        .bind(t.deadline.map(ts))
        .bind(ts(t.updated_at))
        .bind(t.completed_at.map(ts))
        .bind(t.id.to_string())
        .execute(&self.pool)
        .await?;
        Ok(r.rows_affected() > 0)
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

    /// Matching tasks, oldest first.
    pub async fn list(&self, f: &TaskFilter) -> Result<Vec<Task>, StorageError> {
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
        if f.unassigned_only {
            clauses.push("assignee_id IS NULL".to_string());
        }
        if f.top_level_only {
            clauses.push("parent_id IS NULL".to_string());
        }
        if !f.statuses.is_empty() {
            clauses.push(format!(
                "status IN ({})",
                vec!["?"; f.statuses.len()].join(",")
            ));
            binds.extend(f.statuses.iter().map(|s| s.as_str().to_string()));
        }
        let filter = if clauses.is_empty() {
            String::new()
        } else {
            format!(" WHERE {}", clauses.join(" AND "))
        };
        let sql = format!("SELECT {COLS} FROM tasks{filter} ORDER BY created_at, id");
        let mut q = sqlx::query(sqlx::AssertSqlSafe(sql));
        for b in binds {
            q = q.bind(b);
        }
        let rows = q.fetch_all(&self.pool).await?;
        rows.iter().map(from_row).collect()
    }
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
        status_reason: r
            .get::<Option<String>, _>("status_reason")
            .map(|s| serde_json::from_str(&s))
            .transpose()?,
        spec: serde_json::from_str(r.get("spec"))?,
        result: r
            .get::<Option<String>, _>("result")
            .map(|s| serde_json::from_str(&s))
            .transpose()?,
        deadline: r
            .get::<Option<String>, _>("deadline")
            .map(|s| parse_ts(&s))
            .transpose()?,
        created_at: parse_ts(r.get("created_at"))?,
        updated_at: parse_ts(r.get("updated_at"))?,
        completed_at: r
            .get::<Option<String>, _>("completed_at")
            .map(|s| parse_ts(&s))
            .transpose()?,
    })
}
