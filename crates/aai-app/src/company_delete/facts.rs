//! What a company holds, what of it is running, and what is kept of it.

use super::storage;
use crate::AppCore;
use aai_automation::WorkflowRunId;
use aai_core::id::{CompanyId, EmployeeId, TaskId};
use aai_core::{CoreError, CoreResult};
use aai_git::{GitCli, WorktreeManager};
use aai_storage::sqlx::sqlite::SqliteRow;
use aai_storage::sqlx::{self, Row, SqliteConnection, SqlitePool};
use serde::Serialize;
use std::path::PathBuf;
use std::str::FromStr;

/// Everything that goes, counted.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct CompanyContents {
    /// Retired ones included: they go too.
    pub employees: i64,
    pub tasks: i64,
    /// Tasks not finished or cancelled.
    pub open_tasks: i64,
    pub projects: i64,
    pub goals: i64,
    /// Conversations with at least one message.
    pub chats: i64,
    pub automations: i64,
    /// What it and its people know: notes, facts and lessons.
    pub knowledge: i64,
    /// Knowledge Base documents.
    pub documents: i64,
    /// Copies the app made of files the owner picked for analysis.
    pub analysis_copies: i64,
    /// Actions and questions waiting for the owner's answer.
    pub waiting: i64,
}

/// Recorded use of AI models. It stays.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct RecordedUse {
    pub requests: i64,
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub known_cost_usd: f64,
    pub unpriced_requests: i64,
    /// Work through an agent app on this PC.
    pub app_launches: i64,
    pub app_input_tokens: i64,
    pub app_output_tokens: i64,
    /// The app's own estimate, not a bill. `None`: it gave none.
    pub app_estimate_usd: Option<f64>,
}

impl RecordedUse {
    pub(super) fn from_row(r: &SqliteRow) -> Result<Self, sqlx::Error> {
        Ok(Self {
            requests: r.try_get("requests")?,
            input_tokens: r.try_get("input_tokens")?,
            output_tokens: r.try_get("output_tokens")?,
            known_cost_usd: r.try_get("known_cost_usd")?,
            unpriced_requests: r.try_get("unpriced_requests")?,
            app_launches: r.try_get("app_launches")?,
            app_input_tokens: r.try_get("app_input_tokens")?,
            app_output_tokens: r.try_get("app_output_tokens")?,
            app_estimate_usd: r.try_get("app_estimate_usd")?,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RunningKind {
    Task,
    ChatAnswer,
    Automation,
    RepositoryAction,
}

/// Something that has to end before the company can go.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RunningPiece {
    pub kind: RunningKind,
    pub title: String,
}

/// A working copy that holds changes. It is left on disk.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct KeptWorktree {
    pub branch: String,
    pub path: PathBuf,
    /// Files changed since the branch began. `None`: could not be read, so
    /// it may hold changes.
    pub changed_files: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CompanyDeletionPreview {
    pub name: String,
    pub contents: CompanyContents,
    pub recorded: RecordedUse,
    pub running: Vec<RunningPiece>,
    pub worktrees: Vec<KeptWorktree>,
    /// The company's folder, when there is one. It is left on disk.
    pub folder: Option<PathBuf>,
    /// Connections only this company uses. They are removed with their
    /// credentials.
    pub connections_removed: Vec<String>,
    /// Automations of no company that name this one. They are switched off.
    pub automations_switched_off: Vec<String>,
}

/// Billed requests belong to their employee's company, else their task's
/// (as aai-analytics attributes them). Agent-app launches are counted as
/// aai-budget counts them: its runs' and its chat answers'.
const RECORDED: &str = "SELECT b.*, a.*
     FROM (SELECT COUNT(*) AS requests, COALESCE(SUM(u.input_tokens), 0) AS input_tokens,
                  COALESCE(SUM(u.output_tokens), 0) AS output_tokens,
                  COALESCE(SUM(u.cost_usd), 0.0) AS known_cost_usd,
                  COALESCE(SUM(u.success = 1 AND u.cost_usd IS NULL), 0) AS unpriced_requests
             FROM model_usage u
             LEFT JOIN employees e ON e.id = u.employee_id
             LEFT JOIN tasks t ON t.id = u.task_id
            WHERE COALESCE(e.company_id, t.company_id) = ?1) b,
          (SELECT COUNT(*) AS app_launches, COALESCE(SUM(l.input_tokens), 0) AS app_input_tokens,
                  COALESCE(SUM(l.output_tokens), 0) AS app_output_tokens,
                  SUM(l.estimate) AS app_estimate_usd
             FROM (SELECT x.input_tokens, x.output_tokens, x.cli_estimate_usd AS estimate
                     FROM ext_run_usage x JOIN agent_runs r ON r.id = x.run_id
                     LEFT JOIN employees e ON e.id = r.employee_id
                    WHERE COALESCE(e.company_id, r.company_id) = ?1
                   UNION ALL
                   SELECT c.input_tokens, c.output_tokens, c.reported_cost_usd
                     FROM chat_replies c
                    WHERE c.company_id = ?1 AND c.path = 'cli' AND c.agent_id IS NOT NULL) l) a";

const CONTENTS: &str = "SELECT
    (SELECT COUNT(*) FROM employees WHERE company_id = ?1) AS employees,
    (SELECT COUNT(*) FROM tasks WHERE company_id = ?1) AS tasks,
    (SELECT COUNT(*) FROM tasks WHERE company_id = ?1
        AND status NOT IN ('completed', 'cancelled')) AS open_tasks,
    (SELECT COUNT(*) FROM projects WHERE company_id = ?1) AS projects,
    (SELECT COUNT(*) FROM company_goals WHERE company_id = ?1) AS goals,
    (SELECT COUNT(*) FROM comms_channels c
      WHERE (c.company_id = ?1
             OR EXISTS (SELECT 1 FROM employees e WHERE e.company_id = ?1
                        AND (c.direct_key LIKE 'employee:' || e.id || '|%'
                             OR c.direct_key LIKE '%|employee:' || e.id)))
        AND EXISTS (SELECT 1 FROM comms_messages m WHERE m.channel_id = c.id)) AS chats,
    (SELECT COUNT(*) FROM automation_workflows
      WHERE company_id = ?1 AND deleted_at IS NULL) AS automations,
    (SELECT COUNT(*) FROM memories
      WHERE (scope_level IN ('company', 'shared') AND scope_id = ?1)
         OR (scope_level = 'employee' AND scope_id IN (SELECT id FROM employees WHERE company_id = ?1))
         OR (scope_level = 'department' AND scope_id IN (SELECT id FROM departments WHERE company_id = ?1))
         OR (scope_level = 'project' AND scope_id IN (SELECT id FROM projects WHERE company_id = ?1))
         OR (scope_level = 'task' AND scope_id IN (SELECT id FROM tasks WHERE company_id = ?1))) AS knowledge,
    (SELECT COUNT(*) FROM knowledge_documents WHERE company_id = ?1) AS documents,
    (SELECT COUNT(*) FROM analysis_authorisations a, json_each(a.files) f
      WHERE a.company_id = ?1 AND a.revoked_at IS NULL
        AND f.value LIKE 'analysis/' || a.task_id || '/%') AS analysis_copies,
    (SELECT COUNT(*) FROM tool_approvals WHERE status = 'pending' AND (company_id = ?1
         OR employee_id IN (SELECT id FROM employees WHERE company_id = ?1)))
      + (SELECT COUNT(*) FROM employee_questions WHERE status = 'open' AND company_id = ?1)
      + (SELECT COUNT(*) FROM spend_check_ins WHERE answer IS NULL AND company_id = ?1) AS waiting";

/// Automations without a company whose definition names the company or
/// something in it: the same test as the trigger of migration 0126.
const NAMED_BY: &str = "SELECT name FROM automation_workflows w
     WHERE w.company_id IS NULL AND w.enabled = 1 AND w.deleted_at IS NULL
       AND (instr(w.definition, ?1) > 0
            OR EXISTS (SELECT 1 FROM employees x WHERE x.company_id = ?1 AND instr(w.definition, x.id) > 0)
            OR EXISTS (SELECT 1 FROM departments x WHERE x.company_id = ?1 AND instr(w.definition, x.id) > 0)
            OR EXISTS (SELECT 1 FROM projects x WHERE x.company_id = ?1 AND instr(w.definition, x.id) > 0)
            OR EXISTS (SELECT 1 FROM tasks x WHERE x.company_id = ?1 AND instr(w.definition, x.id) > 0))
     ORDER BY w.name";

/// An installation has no line of its own: an employee's work runs it, and
/// that is looked for in memory.
const RUNNING: &str = "SELECT 'automation' AS kind, w.name AS title
       FROM automation_runs r JOIN automation_workflows w ON w.id = r.workflow_id
      WHERE w.company_id = ?1 AND r.status = 'running'
     UNION ALL
     SELECT 'repository_action', a.name FROM repo_action_runs a JOIN tasks t ON t.id = a.task_id
      WHERE t.company_id = ?1 AND a.status = 'running'";

fn ids<T: FromStr>(what: &str, rows: Vec<String>) -> CoreResult<Vec<T>> {
    rows.into_iter()
        .map(|s| {
            s.parse()
                .map_err(|_| CoreError::Storage(format!("{what} id {s:?}")))
        })
        .collect()
}

pub(super) async fn employees(
    pool: &SqlitePool,
    company: CompanyId,
) -> CoreResult<Vec<EmployeeId>> {
    let rows = sqlx::query_scalar("SELECT id FROM employees WHERE company_id = ?")
        .bind(company.to_string())
        .fetch_all(pool)
        .await
        .map_err(storage)?;
    ids("employee", rows)
}

/// Queued, waiting and running ones: none may go on after a stop.
pub(super) async fn unfinished_automation_runs(
    pool: &SqlitePool,
    company: CompanyId,
) -> CoreResult<Vec<WorkflowRunId>> {
    let rows = sqlx::query_scalar(
        "SELECT r.id FROM automation_runs r JOIN automation_workflows w ON w.id = r.workflow_id
         WHERE w.company_id = ? AND r.finished_at IS NULL",
    )
    .bind(company.to_string())
    .fetch_all(pool)
    .await
    .map_err(storage)?;
    ids("automation run", rows)
}

/// Repository actions running in the work folder of one of its tasks.
pub(super) async fn repository_actions(
    pool: &SqlitePool,
    company: CompanyId,
) -> CoreResult<Vec<uuid::Uuid>> {
    let rows = sqlx::query_scalar(
        "SELECT a.id FROM repo_action_runs a JOIN tasks t ON t.id = a.task_id
         WHERE t.company_id = ? AND a.status = 'running'",
    )
    .bind(company.to_string())
    .fetch_all(pool)
    .await
    .map_err(storage)?;
    ids("repository action run", rows)
}

/// Its employees and tasks.
pub(super) async fn members(
    conn: &mut SqliteConnection,
    company: CompanyId,
) -> CoreResult<(Vec<EmployeeId>, Vec<TaskId>)> {
    let employees = sqlx::query_scalar("SELECT id FROM employees WHERE company_id = ?")
        .bind(company.to_string())
        .fetch_all(&mut *conn)
        .await
        .map_err(storage)?;
    let tasks = sqlx::query_scalar("SELECT id FROM tasks WHERE company_id = ?")
        .bind(company.to_string())
        .fetch_all(&mut *conn)
        .await
        .map_err(storage)?;
    Ok((ids("employee", employees)?, ids("task", tasks)?))
}

/// What the database says is under way.
pub(super) async fn running_on_record(
    conn: &mut SqliteConnection,
    company: CompanyId,
) -> CoreResult<Vec<RunningPiece>> {
    let rows: Vec<(String, String)> = sqlx::query_as(RUNNING)
        .bind(company.to_string())
        .fetch_all(conn)
        .await
        .map_err(storage)?;
    Ok(rows
        .into_iter()
        .map(|(kind, title)| RunningPiece {
            kind: match kind.as_str() {
                "automation" => RunningKind::Automation,
                _ => RunningKind::RepositoryAction,
            },
            title,
        })
        .collect())
}

/// Write down what outlives the company, before its rows go.
pub(super) async fn keep_record(
    conn: &mut SqliteConnection,
    company: CompanyId,
    name: &str,
    by: &str,
    cleanup: &super::cleanup::Cleanup,
) -> CoreResult<()> {
    let id = company.to_string();
    let used = sqlx::query(RECORDED)
        .bind(&id)
        .fetch_one(&mut *conn)
        .await
        .map_err(storage)?;
    let used = RecordedUse::from_row(&used).map_err(storage)?;
    sqlx::query(
        "INSERT INTO deleted_companies (id, name, deleted_at, deleted_by, employees, tasks,
             requests, input_tokens, output_tokens, known_cost_usd, unpriced_requests,
             app_launches, app_input_tokens, app_output_tokens, app_estimate_usd, cleanup)
         VALUES (?1, ?2, ?3, ?4,
             (SELECT COUNT(*) FROM employees WHERE company_id = ?1),
             (SELECT COUNT(*) FROM tasks WHERE company_id = ?1),
             ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
    )
    .bind(&id)
    .bind(name)
    .bind(aai_storage::ts(aai_core::now()))
    .bind(by)
    .bind(used.requests)
    .bind(used.input_tokens)
    .bind(used.output_tokens)
    .bind(used.known_cost_usd)
    .bind(used.unpriced_requests)
    .bind(used.app_launches)
    .bind(used.app_input_tokens)
    .bind(used.app_output_tokens)
    .bind(used.app_estimate_usd)
    .bind(cleanup.to_json()?)
    .execute(&mut *conn)
    .await
    .map_err(storage)?;
    // A task's title is the company's content and goes; its id is enough to
    // say whose the request was.
    sqlx::query(
        "INSERT INTO deleted_company_refs (id, company_id, kind, name)
         SELECT id, company_id, 'employee', name FROM employees WHERE company_id = ?1
         UNION ALL
         SELECT id, company_id, 'task', NULL FROM tasks WHERE company_id = ?1",
    )
    .bind(&id)
    .execute(&mut *conn)
    .await
    .map_err(storage)?;
    Ok(())
}

impl AppCore {
    /// Work and chat answers of the company this process is busy with.
    pub(super) async fn running_in_memory(
        &self,
        company: CompanyId,
    ) -> CoreResult<Vec<RunningPiece>> {
        let mut out: Vec<RunningPiece> = self
            .work_running()
            .into_iter()
            .filter(|w| w.company_id == company)
            .map(|w| RunningPiece {
                kind: RunningKind::Task,
                title: w.task_title,
            })
            .collect();
        for id in self.chat_writing() {
            let e = self.org.get_employee(id).await?;
            if e.company_id == company {
                out.push(RunningPiece {
                    kind: RunningKind::ChatAnswer,
                    title: e.name,
                });
            }
        }
        Ok(out)
    }

    pub(super) async fn running_now(&self, company: CompanyId) -> CoreResult<Vec<RunningPiece>> {
        // A repository action the app closed under is over, not running.
        self.settle_interrupted_actions().await?;
        let mut out = self.running_in_memory(company).await?;
        let mut conn = self.db.pool().acquire().await.map_err(storage)?;
        out.extend(running_on_record(&mut conn, company).await?);
        Ok(out)
    }

    pub(super) async fn deletion_preview(
        &self,
        company: CompanyId,
    ) -> CoreResult<CompanyDeletionPreview> {
        let name = self.org.get_company(company).await?.name;
        let pool = self.db.pool();
        let id = company.to_string();
        let c = sqlx::query(CONTENTS)
            .bind(&id)
            .fetch_one(pool)
            .await
            .map_err(storage)?;
        let count = |column: &str| c.try_get::<i64, _>(column).map_err(storage);
        let contents = CompanyContents {
            employees: count("employees")?,
            tasks: count("tasks")?,
            open_tasks: count("open_tasks")?,
            projects: count("projects")?,
            goals: count("goals")?,
            chats: count("chats")?,
            automations: count("automations")?,
            knowledge: count("knowledge")?,
            documents: count("documents")?,
            analysis_copies: count("analysis_copies")?,
            waiting: count("waiting")?,
        };
        let recorded = sqlx::query(RECORDED)
            .bind(&id)
            .fetch_one(pool)
            .await
            .map_err(storage)?;
        let automations_switched_off = sqlx::query_scalar(NAMED_BY)
            .bind(&id)
            .fetch_all(pool)
            .await
            .map_err(storage)?;
        let folder = aai_workforce::company_workspace(self.workspaces_dir(), Some(company));
        Ok(CompanyDeletionPreview {
            name,
            contents,
            recorded: RecordedUse::from_row(&recorded).map_err(storage)?,
            running: self.running_now(company).await?,
            worktrees: self.kept_worktrees(company).await?,
            folder: folder.is_dir().then_some(folder),
            connections_removed: self.plan_cleanup(company).await?.names,
            automations_switched_off,
        })
    }

    /// Working copies of the company's people that hold changes, or that
    /// could not be read.
    async fn kept_worktrees(&self, company: CompanyId) -> CoreResult<Vec<KeptWorktree>> {
        let pool = self.db.pool();
        let rows = sqlx::query_scalar(
            "SELECT id FROM git_worktrees WHERE status != 'removed'
               AND (employee_id IN (SELECT id FROM employees WHERE company_id = ?1)
                    OR task_id IN (SELECT id FROM tasks WHERE company_id = ?1))
             ORDER BY branch",
        )
        .bind(company.to_string())
        .fetch_all(pool)
        .await
        .map_err(storage)?;
        // Lookups only: the registry of worktrees and what changed in each.
        let git = WorktreeManager::new(pool.clone(), GitCli::new(), self.workspaces_dir());
        let mut out = Vec::new();
        for id in ids("worktree", rows)? {
            let Some(w) = git.get(id).await?.filter(|w| w.path.exists()) else {
                continue;
            };
            let changed_files = match git.changed_paths(&w).await {
                Ok(paths) => Some(paths.len()),
                Err(e) => {
                    tracing::warn!(worktree = %id, error = %e, "a working copy could not be read");
                    None
                }
            };
            if changed_files != Some(0) {
                out.push(KeptWorktree {
                    branch: w.branch,
                    path: w.path,
                    changed_files,
                });
            }
        }
        Ok(out)
    }
}
