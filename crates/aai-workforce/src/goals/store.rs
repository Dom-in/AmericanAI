//! Company goals and their links to projects and tasks (migration
//! `0103_company_goals.sql`). Every write checks that the goal and what is
//! linked to it belong to the same company.

use aai_core::id::{CompanyId, ProjectId, TaskId};
use aai_core::{CoreError, CoreResult};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::sqlite::SqliteRow;
use sqlx::{Row, SqlitePool};
use uuid::Uuid;

/// A goal's id.
pub type GoalId = Uuid;

/// The longest goal title, in characters.
pub const GOAL_TITLE_MAX_CHARS: usize = 160;
/// The longest reason, in characters. It goes into every run that works
/// towards the goal, so it is kept short.
pub const GOAL_WHY_MAX_CHARS: usize = 1_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GoalStatus {
    /// Being worked towards; employees are told about it.
    Active,
    /// Kept with its links, but employees are not told about it.
    Paused,
    Reached,
    Dropped,
}

impl GoalStatus {
    fn as_str(self) -> &'static str {
        match self {
            GoalStatus::Active => "active",
            GoalStatus::Paused => "paused",
            GoalStatus::Reached => "reached",
            GoalStatus::Dropped => "dropped",
        }
    }

    fn parse(s: &str) -> CoreResult<Self> {
        Ok(match s {
            "active" => GoalStatus::Active,
            "paused" => GoalStatus::Paused,
            "reached" => GoalStatus::Reached,
            "dropped" => GoalStatus::Dropped,
            other => return Err(internal(format!("unknown goal status {other}"))),
        })
    }

    /// Reached and dropped goals take no new links.
    pub fn is_closed(self) -> bool {
        matches!(self, GoalStatus::Reached | GoalStatus::Dropped)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Goal {
    pub id: GoalId,
    pub company_id: CompanyId,
    pub title: String,
    /// Why it matters; may be empty.
    pub why: String,
    pub status: GoalStatus,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// What the owner types for a goal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GoalEdit {
    pub title: String,
    #[serde(default)]
    pub why: String,
    pub status: GoalStatus,
}

/// What can be linked to a goal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "id", rename_all = "snake_case")]
pub enum GoalTarget {
    Project(ProjectId),
    Task(TaskId),
}

/// Where a task's goal comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GoalVia {
    /// Linked to the task itself.
    Task,
    /// Linked to a task this one is part of.
    Parent,
    /// Linked to the task's project.
    Project,
}

/// The goal one task works towards.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskGoal {
    pub task_id: TaskId,
    pub goal_id: GoalId,
    pub via: GoalVia,
    /// The task is completed.
    pub done: bool,
    /// The task is cancelled, so it does not count.
    pub cancelled: bool,
}

/// A project linked to a goal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectGoal {
    pub project_id: ProjectId,
    pub goal_id: GoalId,
}

#[derive(Debug, Clone)]
pub struct GoalStore {
    pool: SqlitePool,
}

fn internal(e: impl std::fmt::Display) -> CoreError {
    CoreError::Internal(format!("goal store: {e}"))
}

fn time(row: &SqliteRow, column: &str) -> CoreResult<DateTime<Utc>> {
    let s: String = row.try_get(column).map_err(internal)?;
    Ok(DateTime::parse_from_rfc3339(&s)
        .map_err(internal)?
        .with_timezone(&Utc))
}

fn id<T: std::str::FromStr<Err = uuid::Error>>(row: &SqliteRow, column: &str) -> CoreResult<T> {
    let s: String = row.try_get(column).map_err(internal)?;
    s.parse().map_err(internal)
}

fn goal(row: &SqliteRow) -> CoreResult<Goal> {
    let status: String = row.try_get("status").map_err(internal)?;
    Ok(Goal {
        id: id(row, "id")?,
        company_id: id(row, "company_id")?,
        title: row.try_get("title").map_err(internal)?,
        why: row.try_get("why").map_err(internal)?,
        status: GoalStatus::parse(&status)?,
        created_at: time(row, "created_at")?,
        updated_at: time(row, "updated_at")?,
    })
}

/// The edit as stored (one-line title, trimmed reason), or why it is refused.
fn checked(edit: &GoalEdit) -> CoreResult<(String, String)> {
    let title = edit.title.split_whitespace().collect::<Vec<_>>().join(" ");
    if title.is_empty() {
        return Err(CoreError::Invalid("a goal needs a name".into()));
    }
    let chars = title.chars().count();
    if chars > GOAL_TITLE_MAX_CHARS {
        return Err(CoreError::Invalid(format!(
            "the goal is {chars} characters long; the limit is {GOAL_TITLE_MAX_CHARS}"
        )));
    }
    let why = edit
        .why
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .trim()
        .to_string();
    let chars = why.chars().count();
    if chars > GOAL_WHY_MAX_CHARS {
        return Err(CoreError::Invalid(format!(
            "the reason is {chars} characters long; the limit is {GOAL_WHY_MAX_CHARS}"
        )));
    }
    Ok((title, why))
}

/// Each task of a company with the goal it works towards: its own link, else
/// the nearest parent task's, else its project's. `?1` is the company and
/// `?2` one task, or NULL for all of them. Links to another company's goal
/// cannot be written, and are not followed here either.
const TASK_GOALS: &str = "
WITH RECURSIVE up(task_id, at_id, depth) AS (
    SELECT id, id, 0 FROM tasks WHERE company_id = ?1 AND (?2 IS NULL OR id = ?2)
    UNION ALL
    SELECT up.task_id, t.parent_id, up.depth + 1
    FROM up JOIN tasks t ON t.id = up.at_id
    WHERE t.parent_id IS NOT NULL AND up.depth < 64
      AND NOT EXISTS (SELECT 1 FROM goal_tasks l WHERE l.task_id = up.at_id)
),
nearest AS (
    SELECT up.task_id, l.goal_id, up.depth FROM up JOIN goal_tasks l ON l.task_id = up.at_id
)
SELECT t.id AS task_id, t.status AS status, g.id AS goal_id,
       CASE WHEN n.depth = 0 THEN 'task' WHEN n.depth > 0 THEN 'parent' ELSE 'project' END AS via
FROM tasks t
LEFT JOIN nearest n ON n.task_id = t.id
LEFT JOIN goal_projects p ON p.project_id = t.project_id
JOIN company_goals g ON g.id = COALESCE(n.goal_id, p.goal_id) AND g.company_id = t.company_id
WHERE t.company_id = ?1 AND (?2 IS NULL OR t.id = ?2)
ORDER BY t.created_at, t.id";

impl GoalStore {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    /// A company's goals, oldest first.
    pub async fn list(&self, company: CompanyId) -> CoreResult<Vec<Goal>> {
        sqlx::query("SELECT * FROM company_goals WHERE company_id = ? ORDER BY created_at, id")
            .bind(company.to_string())
            .fetch_all(&self.pool)
            .await
            .map_err(internal)?
            .iter()
            .map(goal)
            .collect()
    }

    /// One goal of `company`. Another company's goal is "not found".
    pub async fn get(&self, company: CompanyId, goal_id: GoalId) -> CoreResult<Goal> {
        sqlx::query("SELECT * FROM company_goals WHERE id = ? AND company_id = ?")
            .bind(goal_id.to_string())
            .bind(company.to_string())
            .fetch_optional(&self.pool)
            .await
            .map_err(internal)?
            .map(|r| goal(&r))
            .transpose()?
            .ok_or_else(|| CoreError::not_found("goal", goal_id))
    }

    pub async fn create(&self, company: CompanyId, edit: &GoalEdit) -> CoreResult<Goal> {
        let (title, why) = checked(edit)?;
        let now = Utc::now();
        let new = Goal {
            id: Uuid::now_v7(),
            company_id: company,
            title,
            why,
            status: edit.status,
            created_at: now,
            updated_at: now,
        };
        sqlx::query(
            "INSERT INTO company_goals (id, company_id, title, why, status, created_at, updated_at)
             VALUES (?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(new.id.to_string())
        .bind(company.to_string())
        .bind(&new.title)
        .bind(&new.why)
        .bind(new.status.as_str())
        .bind(now.to_rfc3339())
        .bind(now.to_rfc3339())
        .execute(&self.pool)
        .await
        .map_err(internal)?;
        Ok(new)
    }

    pub async fn update(
        &self,
        company: CompanyId,
        goal_id: GoalId,
        edit: &GoalEdit,
    ) -> CoreResult<Goal> {
        let (title, why) = checked(edit)?;
        sqlx::query(
            "UPDATE company_goals SET title = ?, why = ?, status = ?, updated_at = ?
             WHERE id = ? AND company_id = ?",
        )
        .bind(title)
        .bind(why)
        .bind(edit.status.as_str())
        .bind(Utc::now().to_rfc3339())
        .bind(goal_id.to_string())
        .bind(company.to_string())
        .execute(&self.pool)
        .await
        .map_err(internal)?;
        // Not found when it is not this company's goal.
        self.get(company, goal_id).await
    }

    /// Link `target` to `goal_id` (replacing the goal it had), or with `None`
    /// take its link away.
    pub async fn link(
        &self,
        company: CompanyId,
        target: GoalTarget,
        goal_id: Option<GoalId>,
    ) -> CoreResult<()> {
        let (what, target_id, owned, unlink, link) = match target {
            GoalTarget::Project(p) => (
                "project",
                p.to_string(),
                "SELECT 1 FROM projects WHERE id = ? AND company_id = ?",
                "DELETE FROM goal_projects WHERE project_id = ?",
                "INSERT INTO goal_projects (project_id, goal_id, linked_at) VALUES (?, ?, ?)
                 ON CONFLICT (project_id) DO UPDATE
                 SET goal_id = excluded.goal_id, linked_at = excluded.linked_at",
            ),
            GoalTarget::Task(t) => (
                "task",
                t.to_string(),
                "SELECT 1 FROM tasks WHERE id = ? AND company_id = ?",
                "DELETE FROM goal_tasks WHERE task_id = ?",
                "INSERT INTO goal_tasks (task_id, goal_id, linked_at) VALUES (?, ?, ?)
                 ON CONFLICT (task_id) DO UPDATE
                 SET goal_id = excluded.goal_id, linked_at = excluded.linked_at",
            ),
        };
        let owned: Option<i64> = sqlx::query_scalar(owned)
            .bind(&target_id)
            .bind(company.to_string())
            .fetch_optional(&self.pool)
            .await
            .map_err(internal)?;
        if owned.is_none() {
            return Err(CoreError::not_found(what, target_id));
        }
        let Some(goal_id) = goal_id else {
            sqlx::query(unlink)
                .bind(&target_id)
                .execute(&self.pool)
                .await
                .map_err(internal)?;
            return Ok(());
        };
        if self.get(company, goal_id).await?.status.is_closed() {
            return Err(CoreError::Invalid(
                "this goal is closed; make it active again before linking work to it".into(),
            ));
        }
        sqlx::query(link)
            .bind(&target_id)
            .bind(goal_id.to_string())
            .bind(Utc::now().to_rfc3339())
            .execute(&self.pool)
            .await
            .map_err(internal)?;
        Ok(())
    }

    /// The projects linked to a goal of `company`.
    pub async fn project_goals(&self, company: CompanyId) -> CoreResult<Vec<ProjectGoal>> {
        sqlx::query(
            "SELECT l.project_id, l.goal_id FROM goal_projects l
             JOIN company_goals g ON g.id = l.goal_id
             WHERE g.company_id = ? ORDER BY l.linked_at, l.project_id",
        )
        .bind(company.to_string())
        .fetch_all(&self.pool)
        .await
        .map_err(internal)?
        .iter()
        .map(|r| {
            Ok(ProjectGoal {
                project_id: id(r, "project_id")?,
                goal_id: id(r, "goal_id")?,
            })
        })
        .collect()
    }

    async fn resolve(&self, company: CompanyId, task: Option<TaskId>) -> CoreResult<Vec<TaskGoal>> {
        sqlx::query(TASK_GOALS)
            .bind(company.to_string())
            .bind(task.map(|t| t.to_string()))
            .fetch_all(&self.pool)
            .await
            .map_err(internal)?
            .iter()
            .map(|r| {
                let via: String = r.try_get("via").map_err(internal)?;
                let status: String = r.try_get("status").map_err(internal)?;
                Ok(TaskGoal {
                    task_id: id(r, "task_id")?,
                    goal_id: id(r, "goal_id")?,
                    via: match via.as_str() {
                        "task" => GoalVia::Task,
                        "parent" => GoalVia::Parent,
                        _ => GoalVia::Project,
                    },
                    done: status == "completed",
                    cancelled: status == "cancelled",
                })
            })
            .collect()
    }

    /// Every task of `company` that works towards a goal.
    pub async fn task_goals(&self, company: CompanyId) -> CoreResult<Vec<TaskGoal>> {
        self.resolve(company, None).await
    }

    /// The goal one task works towards, whatever the goal's status.
    pub async fn goal_of_task(&self, company: CompanyId, task: TaskId) -> CoreResult<Option<Goal>> {
        match self.resolve(company, Some(task)).await?.first() {
            Some(t) => self.get(company, t.goal_id).await.map(Some),
            None => Ok(None),
        }
    }
}
