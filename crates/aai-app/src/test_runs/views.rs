//! What the Testing page asks for and gets.

use aai_core::id::{CompanyId, EmployeeId, ProjectId, RunId, TaskId};
use aai_git::RepositoryId;
use aai_projectkit::testruns::TestRunRow;
pub use aai_projectkit::testruns::{ResultFilter, TestCounts, TestRunSource, TestStatus};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Id of a test run.
pub type TestRunId = Uuid;

#[derive(Debug, Clone, Deserialize)]
pub struct TestRunQuery {
    pub company: CompanyId,
    #[serde(default)]
    pub project: Option<ProjectId>,
    #[serde(default)]
    pub task: Option<TaskId>,
    #[serde(default)]
    pub result: Option<ResultFilter>,
    /// Continue after this run ([`TestRunPage::next`]).
    #[serde(default)]
    pub before: Option<Uuid>,
    /// 1 to [`super::MAX_PAGE_RUNS`]; [`super::PAGE_RUNS`] when absent.
    #[serde(default)]
    pub limit: Option<u32>,
}

impl TestRunQuery {
    /// Every run of the company.
    pub fn company(company: CompanyId) -> Self {
        Self {
            company,
            project: None,
            task: None,
            result: None,
            before: None,
            limit: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TestRunView {
    pub id: Uuid,
    pub source: TestRunSource,
    pub task_id: Option<TaskId>,
    /// `None` without a task, or when it no longer exists.
    pub task_title: Option<String>,
    pub project_id: Option<ProjectId>,
    pub project_name: Option<String>,
    pub repository_id: Option<RepositoryId>,
    pub repository_name: Option<String>,
    /// Who ran it, for an employee's run.
    pub employee_id: Option<EmployeeId>,
    /// `None` when the employee no longer exists.
    pub employee_name: Option<String>,
    /// The employee's run (its log) the command belongs to.
    pub agent_run_id: Option<RunId>,
    /// The approved action, while it exists.
    pub action_id: Option<Uuid>,
    pub action_name: Option<String>,
    pub command: String,
    /// Where in the repository it ran; `None` = its top folder.
    pub subfolder: Option<String>,
    pub status: TestStatus,
    pub exit_code: Option<i32>,
    /// Read from the output; `None` when it does not say.
    pub counts: Option<TestCounts>,
    /// The commit the folder was on.
    pub commit: Option<String>,
    /// With changes that were not committed.
    pub uncommitted: bool,
    pub started_at: DateTime<Utc>,
    pub finished_at: Option<DateTime<Utc>>,
    /// The acceptance criterion (from 0) a person used it as proof for.
    pub proof_criterion: Option<u32>,
}

impl From<&TestRunRow> for TestRunView {
    fn from(r: &TestRunRow) -> Self {
        Self {
            id: r.id,
            source: r.source,
            task_id: r.task,
            task_title: r.task_title.clone(),
            project_id: r.project,
            project_name: r.project_name.clone(),
            repository_id: r.repository,
            repository_name: r.repository_name.clone(),
            employee_id: r.employee,
            employee_name: r.employee_name.clone(),
            agent_run_id: r.agent_run,
            action_id: r.action,
            action_name: r.action_name.clone(),
            command: r.command.clone(),
            subfolder: r.subfolder.clone(),
            status: r.status,
            exit_code: r.exit_code,
            counts: r.counts,
            commit: r.commit.clone(),
            uncommitted: r.uncommitted,
            started_at: r.started_at,
            finished_at: r.finished_at,
            proof_criterion: r.proof_criterion,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TestRunPage {
    /// Newest first, without output.
    pub runs: Vec<TestRunView>,
    /// Pass as `before` for the next page; `None` at the end.
    pub next: Option<Uuid>,
}

/// One run with what it printed.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TestRunDetail {
    #[serde(flatten)]
    pub run: TestRunView,
    /// Secrets removed, bounded.
    pub output: String,
    /// Part of a long output was not kept.
    pub output_cut: bool,
    pub error: Option<String>,
    /// The task's acceptance criteria it can be proof for; empty when it
    /// cannot be proof at all.
    pub criteria: Vec<String>,
}

/// Whether the code a run tested is still what is in its folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TestedCode {
    Current,
    /// The code changed since: the result is out of date.
    Changed,
    /// The work folder is gone, so there is nothing to compare.
    FolderGone,
    /// It was not known what exactly was tested.
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TestRunCode {
    pub id: Uuid,
    pub code: TestedCode,
}

/// A repository whose tests can be run for a company.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TestRepository {
    pub id: RepositoryId,
    pub name: String,
    pub project_id: Option<ProjectId>,
}
