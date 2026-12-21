//! Test runs in the database: those of employees (`employee_test_runs`) and,
//! read-only here, the owner's runs of approved test actions
//! (`repo_action_runs`), as one list.

use super::{TestCounts, TestStatus};
use crate::error::{KitResult, ProjectKitError};
use aai_core::id::{CompanyId, EmployeeId, ProjectId, RunId, TaskId};
use aai_git::RepositoryId;
use aai_storage::{Db, StorageError, parse_ts, ts};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::sqlite::SqliteRow;
use sqlx::{Row, SqlitePool};
use uuid::Uuid;

/// Finished runs kept per company. A run used as proof and the newest run of
/// each task are always kept.
const KEEP_RUNS: i64 = 500;

#[derive(Clone)]
pub struct TestRunStore {
    pool: SqlitePool,
}

/// Who started a run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TestRunSource {
    /// An employee, with their own tools.
    Employee,
    /// A person, from an approved action.
    Action,
}

#[derive(Debug, Clone)]
pub struct NewTestRun {
    pub id: Uuid,
    pub company: CompanyId,
    pub employee: EmployeeId,
    pub agent_run: RunId,
    pub task: Option<TaskId>,
    pub repository: Option<RepositoryId>,
    pub command: String,
    pub folder: String,
    pub subfolder: Option<String>,
    /// The folder is the work folder of `task`.
    pub own_folder: bool,
    pub commit: Option<String>,
    pub uncommitted: bool,
    pub started_at: DateTime<Utc>,
}

#[derive(Debug, Clone)]
pub struct TestRunEnd {
    pub status: TestStatus,
    pub exit_code: Option<i32>,
    pub output: String,
    pub output_cut: bool,
    pub error: Option<String>,
    pub counts: Option<TestCounts>,
    pub code_digest: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResultFilter {
    Passed,
    Failed,
    /// Everything that is neither: running, stopped, unclear...
    Other,
}

#[derive(Debug, Clone, Default)]
pub struct TestRunFilter {
    pub company: Option<CompanyId>,
    /// Repositories whose action runs without a task belong to `company`.
    pub repositories: Vec<RepositoryId>,
    pub project: Option<ProjectId>,
    pub task: Option<TaskId>,
    pub result: Option<ResultFilter>,
    /// Only runs older than this one.
    pub before: Option<Uuid>,
    pub limit: u32,
}

/// One run, from either table.
#[derive(Debug, Clone, PartialEq)]
pub struct TestRunRow {
    pub id: Uuid,
    pub source: TestRunSource,
    /// `None`: an action run outside any task.
    pub company: Option<CompanyId>,
    pub task: Option<TaskId>,
    pub task_title: Option<String>,
    pub project: Option<ProjectId>,
    pub project_name: Option<String>,
    pub repository: Option<RepositoryId>,
    pub repository_name: Option<String>,
    pub employee: Option<EmployeeId>,
    pub employee_name: Option<String>,
    pub agent_run: Option<RunId>,
    /// The approved action, while it exists.
    pub action: Option<Uuid>,
    pub action_name: Option<String>,
    pub command: String,
    pub folder: String,
    pub subfolder: Option<String>,
    pub own_folder: bool,
    pub status: TestStatus,
    pub exit_code: Option<i32>,
    /// Empty in lists.
    pub output: String,
    pub output_cut: bool,
    pub error: Option<String>,
    pub counts: Option<TestCounts>,
    pub commit: Option<String>,
    pub uncommitted: bool,
    pub code_digest: Option<String>,
    pub started_at: DateTime<Utc>,
    pub finished_at: Option<DateTime<Utc>>,
    pub proof_criterion: Option<u32>,
}

/// Both tables in one shape. Action runs keep the status their exit code
/// gave; what the counts say about it is applied here, as
/// [`TestStatus::of_exit`] does for employees' runs.
fn all_runs(with_output: bool) -> String {
    let (own, action) = if with_output {
        ("output", "r.output")
    } else {
        ("'' AS output", "''")
    };
    format!(
        "
SELECT u.*, t.title AS task_title, COALESCE(t.project_id, g.project_id) AS project_id,
       p.name AS project_name, g.owner || '/' || g.name AS repository_name,
       e.name AS employee_name
FROM (
    SELECT id, 'employee' AS source, company_id, task_id, repository_id, employee_id,
           agent_run_id, NULL AS action_id, NULL AS action_name, command, folder, subfolder, own_folder,
           status, exit_code, {own}, output_cut, error, tests_passed, tests_failed,
           tests_skipped, commit_id, uncommitted, code_digest, started_at, finished_at,
           proof_criterion
    FROM employee_test_runs
    UNION ALL
    SELECT r.id, 'action', rt.company_id, r.task_id, r.repository_id, NULL,
           NULL, r.action_id, r.name, r.command, r.folder, NULL, r.task_id IS NOT NULL,
           CASE WHEN r.status = 'passed' AND r.tests_failed > 0 THEN 'unclear'
                WHEN r.status = 'passed' AND r.tests_passed = 0 THEN 'no_tests'
                ELSE r.status END,
           r.exit_code, {action}, r.output_cut, r.error, r.tests_passed, r.tests_failed,
           r.tests_skipped, r.code_commit, COALESCE(r.code_uncommitted, 0), r.code_digest,
           r.started_at, r.finished_at, r.proof_criterion
    FROM repo_action_runs r LEFT JOIN tasks rt ON rt.id = r.task_id
    WHERE r.kind = 'test'
) u
LEFT JOIN tasks t ON t.id = u.task_id
LEFT JOIN git_repositories g ON g.id = u.repository_id
LEFT JOIN projects p ON p.id = COALESCE(t.project_id, g.project_id)
LEFT JOIN employees e ON e.id = u.employee_id"
    )
}

fn corrupt(what: impl std::fmt::Display) -> ProjectKitError {
    StorageError::Corrupt(format!("test run {what}")).into()
}

fn opt_id<T: std::str::FromStr>(r: &SqliteRow, column: &str) -> KitResult<Option<T>> {
    r.try_get::<Option<String>, _>(column)?
        .map(|s| s.parse().map_err(|_| corrupt(format!("{column} {s:?}"))))
        .transpose()
}

fn row(r: &SqliteRow) -> KitResult<TestRunRow> {
    let status: String = r.try_get("status")?;
    let passed: Option<u32> = r.try_get("tests_passed")?;
    let failed: Option<u32> = r.try_get("tests_failed")?;
    let skipped: Option<u32> = r.try_get("tests_skipped")?;
    Ok(TestRunRow {
        id: opt_id(r, "id")?.ok_or_else(|| corrupt("without id"))?,
        source: match r.try_get::<String, _>("source")?.as_str() {
            "employee" => TestRunSource::Employee,
            _ => TestRunSource::Action,
        },
        company: opt_id(r, "company_id")?,
        task: opt_id(r, "task_id")?,
        task_title: r.try_get("task_title")?,
        project: opt_id(r, "project_id")?,
        project_name: r.try_get("project_name")?,
        repository: opt_id(r, "repository_id")?,
        repository_name: r.try_get("repository_name")?,
        employee: opt_id(r, "employee_id")?,
        employee_name: r.try_get("employee_name")?,
        agent_run: opt_id(r, "agent_run_id")?,
        action: opt_id(r, "action_id")?,
        action_name: r.try_get("action_name")?,
        command: r.try_get("command")?,
        folder: r.try_get("folder")?,
        subfolder: r.try_get("subfolder")?,
        own_folder: r.try_get("own_folder")?,
        status: TestStatus::parse(&status).ok_or_else(|| corrupt(format!("status {status:?}")))?,
        exit_code: r.try_get("exit_code")?,
        output: r.try_get("output")?,
        output_cut: r.try_get("output_cut")?,
        error: r.try_get("error")?,
        counts: match (passed, failed, skipped) {
            (Some(passed), Some(failed), Some(skipped)) => Some(TestCounts {
                passed,
                failed,
                skipped,
            }),
            _ => None,
        },
        commit: r.try_get("commit_id")?,
        uncommitted: r.try_get("uncommitted")?,
        code_digest: r.try_get("code_digest")?,
        started_at: parse_ts(&r.try_get::<String, _>("started_at")?)?,
        finished_at: r
            .try_get::<Option<String>, _>("finished_at")?
            .map(|s| parse_ts(&s))
            .transpose()?,
        proof_criterion: r.try_get("proof_criterion")?,
    })
}

impl TestRunStore {
    pub fn new(db: &Db) -> Self {
        Self {
            pool: db.pool().clone(),
        }
    }

    /// Record that an employee's test command starts, and drop the oldest
    /// finished runs of the company.
    pub async fn start(&self, n: &NewTestRun) -> KitResult<()> {
        let company = n.company.to_string();
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        sqlx::query("INSERT INTO employee_test_runs (id, company_id, employee_id, agent_run_id, task_id, repository_id, command, folder, subfolder, own_folder, status, commit_id, uncommitted, started_at) VALUES (?,?,?,?,?,?,?,?,?,?,'running',?,?,?)")
            .bind(n.id.to_string())
            .bind(&company)
            .bind(n.employee.to_string())
            .bind(n.agent_run.to_string())
            .bind(n.task.map(|t| t.to_string()))
            .bind(n.repository.map(|r| r.to_string()))
            .bind(&n.command)
            .bind(&n.folder)
            .bind(&n.subfolder)
            .bind(n.own_folder)
            .bind(&n.commit)
            .bind(n.uncommitted)
            .bind(ts(n.started_at))
            .execute(&mut *tx)
            .await?;
        sqlx::query(
            "DELETE FROM employee_test_runs WHERE company_id = ?1 AND status <> 'running' AND proof_at IS NULL
               AND id NOT IN (SELECT id FROM employee_test_runs WHERE company_id = ?1 ORDER BY id DESC LIMIT ?2)
               AND EXISTS (SELECT 1 FROM employee_test_runs n WHERE n.task_id IS employee_test_runs.task_id AND n.id > employee_test_runs.id)",
        )
        .bind(&company)
        .bind(KEEP_RUNS)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(())
    }

    /// Record how a run ended. Works once: an ended run is never rewritten.
    pub async fn finish(&self, id: Uuid, end: &TestRunEnd, now: DateTime<Utc>) -> KitResult<()> {
        let n = sqlx::query("UPDATE employee_test_runs SET status=?, exit_code=?, output=?, output_cut=?, error=?, tests_passed=?, tests_failed=?, tests_skipped=?, code_digest=?, finished_at=? WHERE id=? AND status='running'")
            .bind(end.status.as_str())
            .bind(end.exit_code)
            .bind(&end.output)
            .bind(end.output_cut)
            .bind(&end.error)
            .bind(end.counts.map(|c| c.passed))
            .bind(end.counts.map(|c| c.failed))
            .bind(end.counts.map(|c| c.skipped))
            .bind(&end.code_digest)
            .bind(ts(now))
            .bind(id.to_string())
            .execute(&self.pool)
            .await?
            .rows_affected();
        if n == 0 {
            return Err(ProjectKitError::Conflict(format!(
                "test run {id} is not running"
            )));
        }
        Ok(())
    }

    /// Employees' runs recorded as running.
    pub async fn running(&self) -> KitResult<Vec<Uuid>> {
        sqlx::query_scalar::<_, String>("SELECT id FROM employee_test_runs WHERE status='running'")
            .fetch_all(&self.pool)
            .await?
            .iter()
            .map(|s| s.parse().map_err(|_| corrupt(format!("id {s:?}"))))
            .collect()
    }

    /// Newest first, without output.
    pub async fn list(&self, f: &TestRunFilter) -> KitResult<Vec<TestRunRow>> {
        let mut sql = format!("SELECT x.* FROM ({}) x WHERE 1=1", all_runs(false));
        let mut binds: Vec<String> = Vec::new();
        if let Some(c) = f.company {
            sql.push_str(" AND (x.company_id = ?");
            binds.push(c.to_string());
            if !f.repositories.is_empty() {
                let marks = vec!["?"; f.repositories.len()].join(",");
                sql.push_str(&format!(
                    " OR (x.company_id IS NULL AND x.repository_id IN ({marks}))"
                ));
                binds.extend(f.repositories.iter().map(|r| r.to_string()));
            }
            sql.push(')');
        }
        if let Some(p) = f.project {
            sql.push_str(" AND x.project_id = ?");
            binds.push(p.to_string());
        }
        if let Some(t) = f.task {
            sql.push_str(" AND x.task_id = ?");
            binds.push(t.to_string());
        }
        sql.push_str(match f.result {
            None => "",
            Some(ResultFilter::Passed) => " AND x.status = 'passed'",
            Some(ResultFilter::Failed) => " AND x.status = 'failed'",
            Some(ResultFilter::Other) => " AND x.status NOT IN ('passed', 'failed')",
        });
        if let Some(b) = f.before {
            sql.push_str(" AND x.id < ?");
            binds.push(b.to_string());
        }
        sql.push_str(" ORDER BY x.id DESC LIMIT ?");
        let mut q = sqlx::query(sqlx::AssertSqlSafe(sql));
        for b in binds {
            q = q.bind(b);
        }
        q.bind(f.limit)
            .fetch_all(&self.pool)
            .await?
            .iter()
            .map(row)
            .collect()
    }

    /// One run with its output.
    pub async fn get(&self, id: Uuid) -> KitResult<TestRunRow> {
        let found = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT x.* FROM ({}) x WHERE x.id = ?",
            all_runs(true)
        )))
        .bind(id.to_string())
        .fetch_optional(&self.pool)
        .await?
        .ok_or_else(|| ProjectKitError::NotFound(id.to_string()))?;
        row(&found)
    }

    /// A person used an employee's run as proof for criterion number `criterion`.
    pub async fn mark_proof(&self, id: Uuid, criterion: u32, now: DateTime<Utc>) -> KitResult<()> {
        sqlx::query("UPDATE employee_test_runs SET proof_criterion=?, proof_at=? WHERE id=?")
            .bind(criterion)
            .bind(ts(now))
            .bind(id.to_string())
            .execute(&self.pool)
            .await?;
        Ok(())
    }
}
