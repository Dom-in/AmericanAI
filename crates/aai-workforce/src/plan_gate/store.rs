//! Plan-first options and task plans (migration `0064_plan_first.sql`).

use aai_core::id::{CompanyId, EmployeeId, RunId, TaskId};
use aai_core::{CoreError, CoreResult};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use sqlx::{Row, SqlitePool};

/// Where a plan-first option is set.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "scope", content = "id", rename_all = "snake_case")]
pub enum PlanScope {
    Company(CompanyId),
    Employee(EmployeeId),
    Task(TaskId),
}

impl PlanScope {
    fn parts(&self) -> (&'static str, String) {
        match self {
            Self::Company(c) => ("company", c.to_string()),
            Self::Employee(e) => ("employee", e.to_string()),
            Self::Task(t) => ("task", t.to_string()),
        }
    }
}

/// When an employee must have its plan approved before it may act.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum PlanFirstMode {
    Off,
    Always,
    /// Tasks whose estimated effort is at least `min_effort` (when set), and
    /// every critical-priority task.
    Large {
        min_effort: Option<f64>,
    },
}

/// A plan held for a decision or approved, as the task screen shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskPlanRecord {
    /// The held `plan.submit` call (`tool_approvals.id`).
    pub approval_id: String,
    pub task_id: TaskId,
    pub run_id: RunId,
    /// The owner's edited plan, when it was edited before approval.
    pub edited: Option<String>,
    pub edited_by: Option<String>,
    /// The plan as approved (the edit if there was one), once approved.
    pub approved_text: Option<String>,
}

#[derive(Debug, Clone)]
pub struct PlanStore {
    pool: SqlitePool,
}

pub(crate) fn internal(e: impl std::fmt::Display) -> CoreError {
    CoreError::Internal(format!("plan store: {e}"))
}

fn parse<T: std::str::FromStr>(s: &str, what: &str) -> CoreResult<T> {
    s.parse()
        .map_err(|_| CoreError::Internal(format!("plan store: bad {what} id {s}")))
}

impl PlanStore {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    pub(crate) fn pool(&self) -> &SqlitePool {
        &self.pool
    }

    /// Set (or, with `None`, remove) the option at `scope`. `updated_by` is
    /// the verified person, as `user:<id>`.
    pub async fn set_mode(
        &self,
        scope: PlanScope,
        mode: Option<PlanFirstMode>,
        updated_by: &str,
    ) -> CoreResult<()> {
        let (kind, id) = scope.parts();
        let Some(mode) = mode else {
            sqlx::query("DELETE FROM plan_first_rules WHERE scope = ? AND scope_id = ?")
                .bind(kind)
                .bind(&id)
                .execute(&self.pool)
                .await
                .map_err(internal)?;
            return Ok(());
        };
        let (name, min) = match mode {
            PlanFirstMode::Off => ("off", None),
            PlanFirstMode::Always => ("always", None),
            PlanFirstMode::Large { min_effort } => {
                if min_effort.is_some_and(|m| !m.is_finite() || m < 0.0) {
                    return Err(CoreError::Invalid(
                        "the effort threshold must be zero or more".into(),
                    ));
                }
                ("large", min_effort)
            }
        };
        sqlx::query(
            "INSERT INTO plan_first_rules (scope, scope_id, mode, min_effort, updated_by, updated_at)
             VALUES (?, ?, ?, ?, ?, ?)
             ON CONFLICT(scope, scope_id) DO UPDATE SET mode = excluded.mode,
               min_effort = excluded.min_effort, updated_by = excluded.updated_by,
               updated_at = excluded.updated_at",
        )
        .bind(kind)
        .bind(&id)
        .bind(name)
        .bind(min)
        .bind(updated_by)
        .bind(Utc::now().to_rfc3339())
        .execute(&self.pool)
        .await
        .map_err(internal)?;
        Ok(())
    }

    /// The option set exactly at `scope`, if any.
    pub async fn mode_at(&self, scope: PlanScope) -> CoreResult<Option<PlanFirstMode>> {
        let (kind, id) = scope.parts();
        let row = sqlx::query(
            "SELECT mode, min_effort FROM plan_first_rules WHERE scope = ? AND scope_id = ?",
        )
        .bind(kind)
        .bind(&id)
        .fetch_optional(&self.pool)
        .await
        .map_err(internal)?;
        let Some(row) = row else { return Ok(None) };
        let mode: String = row.try_get("mode").map_err(internal)?;
        Ok(Some(match mode.as_str() {
            "off" => PlanFirstMode::Off,
            "always" => PlanFirstMode::Always,
            "large" => PlanFirstMode::Large {
                min_effort: row.try_get("min_effort").map_err(internal)?,
            },
            other => return Err(internal(format!("unknown plan-first mode {other}"))),
        }))
    }

    /// Whether a person has approved a plan for `task` and it has been handed over.
    pub async fn has_approved_plan(&self, task: TaskId) -> CoreResult<bool> {
        let n: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM task_plans WHERE task_id = ? AND approved_at IS NOT NULL",
        )
        .bind(task.to_string())
        .fetch_one(&self.pool)
        .await
        .map_err(internal)?;
        Ok(n > 0)
    }

    /// Store the owner's edited plan for a held submission, before approving it.
    pub async fn save_edit(
        &self,
        approval_id: &str,
        task: TaskId,
        run: RunId,
        text: &str,
        edited_by: &str,
    ) -> CoreResult<()> {
        let now = Utc::now().to_rfc3339();
        let changed = sqlx::query(
            "INSERT INTO task_plans (approval_id, task_id, run_id, edited, edited_by, edited_at)
             VALUES (?, ?, ?, ?, ?, ?)
             ON CONFLICT(approval_id) DO UPDATE SET edited = excluded.edited,
               edited_by = excluded.edited_by, edited_at = excluded.edited_at
             WHERE task_plans.approved_at IS NULL",
        )
        .bind(approval_id)
        .bind(task.to_string())
        .bind(run.to_string())
        .bind(text)
        .bind(edited_by)
        .bind(&now)
        .execute(&self.pool)
        .await
        .map_err(internal)?
        .rows_affected();
        if changed == 0 {
            return Err(CoreError::Conflict(
                "this plan was already approved; it can no longer be edited".into(),
            ));
        }
        Ok(())
    }

    /// Mark the plan of `approval_id` approved with `text`. Returns the
    /// owner's edit, if any, which is what the employee must follow.
    pub(crate) async fn mark_approved(
        &self,
        approval_id: &str,
        task: TaskId,
        run: RunId,
        submitted: &str,
    ) -> CoreResult<Option<String>> {
        let edited = self.get(approval_id).await?.and_then(|p| p.edited);
        let text = edited.as_deref().unwrap_or(submitted);
        sqlx::query(
            "INSERT INTO task_plans (approval_id, task_id, run_id, approved_text, approved_at)
             VALUES (?, ?, ?, ?, ?)
             ON CONFLICT(approval_id) DO UPDATE SET approved_text = excluded.approved_text,
               approved_at = excluded.approved_at",
        )
        .bind(approval_id)
        .bind(task.to_string())
        .bind(run.to_string())
        .bind(text)
        .bind(Utc::now().to_rfc3339())
        .execute(&self.pool)
        .await
        .map_err(internal)?;
        Ok(edited)
    }

    pub async fn get(&self, approval_id: &str) -> CoreResult<Option<TaskPlanRecord>> {
        let row = sqlx::query(
            "SELECT task_id, run_id, edited, edited_by, approved_text FROM task_plans WHERE approval_id = ?",
        )
        .bind(approval_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(internal)?;
        let Some(row) = row else { return Ok(None) };
        let task: String = row.try_get("task_id").map_err(internal)?;
        let run: String = row.try_get("run_id").map_err(internal)?;
        Ok(Some(TaskPlanRecord {
            approval_id: approval_id.to_string(),
            task_id: parse(&task, "task")?,
            run_id: parse(&run, "run")?,
            edited: row.try_get("edited").map_err(internal)?,
            edited_by: row.try_get("edited_by").map_err(internal)?,
            approved_text: row.try_get("approved_text").map_err(internal)?,
        }))
    }

    /// Every plan record of a task, oldest first.
    pub async fn for_task(&self, task: TaskId) -> CoreResult<Vec<TaskPlanRecord>> {
        let ids: Vec<String> = sqlx::query_scalar(
            "SELECT approval_id FROM task_plans WHERE task_id = ? ORDER BY COALESCE(approved_at, edited_at)",
        )
        .bind(task.to_string())
        .fetch_all(&self.pool)
        .await
        .map_err(internal)?;
        let mut out = Vec::with_capacity(ids.len());
        for id in ids {
            if let Some(p) = self.get(&id).await? {
                out.push(p);
            }
        }
        Ok(out)
    }
}
