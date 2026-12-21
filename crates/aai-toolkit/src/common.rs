//! Shared plumbing: descriptors, argument accessors, the run's organisational
//! context (resolved from stored data, never from the model) and the mapping
//! of service errors onto [`ToolError`]s a model can act on.

use aai_core::RiskLevel;
use aai_core::id::{CompanyId, DepartmentId, EmployeeId, ProjectId, TaskId};
use aai_storage::StorageError;
use aai_tools::{Effect, ExecEnvironment, ResourceLimits, ToolContext, ToolDescriptor, ToolError};
use serde_json::Value;
use sqlx::{Row, SqlitePool};
use std::str::FromStr;
use std::time::Duration;

/// Descriptor shorthand (default limits, version 1.0.0).
#[allow(clippy::too_many_arguments)]
pub(crate) fn describe(
    id: &str,
    name: &str,
    description: &str,
    input_schema: Value,
    output_description: &str,
    permission: &str,
    environment: ExecEnvironment,
    timeout: Duration,
    risk: RiskLevel,
    effect: Effect,
) -> ToolDescriptor {
    ToolDescriptor {
        id: id.to_string(),
        name: name.to_string(),
        description: description.to_string(),
        input_schema,
        output_description: output_description.to_string(),
        permission: permission.to_string(),
        environment,
        timeout,
        limits: ResourceLimits {
            max_output_bytes: 64 * 1024,
            max_input_bytes: 64 * 1024,
        },
        risk,
        effect,
        version: "1.0.0".to_string(),
    }
}

/// The default assessment with a custom summary and risk.
pub(crate) fn assessment(risk: RiskLevel, summary: impl Into<String>) -> aai_tools::CallAssessment {
    aai_tools::CallAssessment {
        risk,
        extra_permissions: Vec::new(),
        summary: one_line(&summary.into(), 200),
    }
}

// ---- argument accessors ------------------------------------------------------
// The gatekeeper validated the arguments against the schema already; these
// still return errors so a call outside the gatekeeper cannot panic.

pub(crate) fn str_arg<'a>(args: &'a Value, key: &str) -> Result<&'a str, ToolError> {
    args.get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| ToolError::InvalidArguments(format!("missing string argument {key:?}")))
}

pub(crate) fn opt_str<'a>(args: &'a Value, key: &str) -> Option<&'a str> {
    args.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

pub(crate) fn opt_bool(args: &Value, key: &str, default: bool) -> bool {
    args.get(key).and_then(Value::as_bool).unwrap_or(default)
}

pub(crate) fn opt_u64(args: &Value, key: &str) -> Option<u64> {
    let v = args.get(key)?;
    v.as_u64().or_else(|| {
        v.as_f64()
            .filter(|f| *f >= 0.0 && f.fract() == 0.0)
            .map(|f| f as u64)
    })
}

pub(crate) fn opt_f64(args: &Value, key: &str) -> Option<f64> {
    args.get(key).and_then(Value::as_f64)
}

pub(crate) fn str_list(args: &Value, key: &str) -> Vec<String> {
    args.get(key)
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

/// Parse a model-supplied id. A malformed id is an argument error.
pub(crate) fn parse_id<T: FromStr>(raw: &str, what: &str) -> Result<T, ToolError> {
    raw.trim()
        .parse()
        .map_err(|_| ToolError::InvalidArguments(format!("{what} {raw:?} is not a valid id")))
}

pub(crate) fn opt_id<T: FromStr>(
    args: &Value,
    key: &str,
    what: &str,
) -> Result<Option<T>, ToolError> {
    opt_str(args, key)
        .map(|raw| parse_id(raw, what))
        .transpose()
}

/// Collapse whitespace and cut to `max` characters, for single-line summaries.
pub(crate) fn one_line(text: &str, max: usize) -> String {
    let collapsed = text.split_whitespace().collect::<Vec<_>>().join(" ");
    cut(&collapsed, max)
}

/// At most `max` characters, with an ellipsis when cut.
pub(crate) fn cut(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        text.to_string()
    } else {
        let mut s: String = text.chars().take(max.saturating_sub(1)).collect();
        s.push('…');
        s
    }
}

// ---- the run's organisational context -------------------------------------------

#[derive(Debug, Clone)]
pub(crate) struct EmployeeRef {
    pub id: EmployeeId,
    pub company: CompanyId,
    pub name: String,
    pub department: Option<DepartmentId>,
    pub manager: Option<EmployeeId>,
}

#[derive(Debug, Clone)]
pub(crate) struct TaskRef {
    pub id: TaskId,
    pub company: CompanyId,
    pub project: Option<ProjectId>,
    pub title: String,
    pub assignee: Option<EmployeeId>,
}

/// Who is acting, for which company, on which task. Built from the
/// [`ToolContext`] (which the runtime builds from stored state) and verified
/// against the database: the employee and the task must belong to the run's
/// company, or no toolkit tool runs.
#[derive(Debug, Clone)]
pub(crate) struct RunInfo {
    pub company: CompanyId,
    pub employee: EmployeeRef,
    pub task: Option<TaskRef>,
}

impl RunInfo {
    /// The run's own task, or an error the model can act on.
    pub fn require_task(&self) -> Result<&TaskRef, ToolError> {
        self.task.as_ref().ok_or_else(|| {
            ToolError::PolicyDenied(
                "this run is not working on a task; the tool needs one (pass task_id where the tool accepts it)"
                    .into(),
            )
        })
    }

    /// Whether the employee may change `task`: it is assigned to them, or it
    /// is the task this run was started for.
    pub fn ensure_own(&self, task: &TaskRef) -> Result<(), ToolError> {
        if task.assignee == Some(self.employee.id)
            || self.task.as_ref().is_some_and(|t| t.id == task.id)
        {
            Ok(())
        } else {
            Err(ToolError::PolicyDenied(format!(
                "task {} is neither assigned to you nor the task of this run; you can only change your own tasks (comment on it instead)",
                task.id
            )))
        }
    }
}

/// Read-only lookups into the organisation and task tables.
#[derive(Clone)]
pub(crate) struct Org {
    pool: SqlitePool,
}

fn corrupt(what: String) -> ToolError {
    ToolError::Storage(StorageError::Corrupt(what))
}

fn stored_id<T: FromStr>(raw: &str, what: &str) -> Result<T, ToolError> {
    raw.parse()
        .map_err(|_| corrupt(format!("{what} id {raw:?}")))
}

fn stored_opt_id<T: FromStr>(raw: Option<String>, what: &str) -> Result<Option<T>, ToolError> {
    raw.as_deref().map(|r| stored_id(r, what)).transpose()
}

impl Org {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    pub async fn employee(&self, id: EmployeeId) -> Result<Option<EmployeeRef>, ToolError> {
        let row = sqlx::query(
            "SELECT company_id, name, department_id, manager_id FROM employees WHERE id = ?",
        )
        .bind(id.to_string())
        .fetch_optional(&self.pool)
        .await?;
        row.map(|r| {
            Ok(EmployeeRef {
                id,
                company: stored_id(r.get::<&str, _>("company_id"), "company")?,
                name: r.get("name"),
                department: stored_opt_id(r.get("department_id"), "department")?,
                manager: stored_opt_id(r.get("manager_id"), "employee")?,
            })
        })
        .transpose()
    }

    pub async fn task(&self, id: TaskId) -> Result<Option<TaskRef>, ToolError> {
        let row = sqlx::query(
            "SELECT company_id, project_id, title, assignee_id FROM tasks WHERE id = ?",
        )
        .bind(id.to_string())
        .fetch_optional(&self.pool)
        .await?;
        row.map(|r| {
            Ok(TaskRef {
                id,
                company: stored_id(r.get::<&str, _>("company_id"), "company")?,
                project: stored_opt_id(r.get("project_id"), "project")?,
                title: r.get("title"),
                assignee: stored_opt_id(r.get("assignee_id"), "employee")?,
            })
        })
        .transpose()
    }

    /// The task if it exists *in this company*. A task of another company is
    /// reported exactly like a missing one, so ids cannot be probed.
    pub async fn task_in(&self, company: CompanyId, id: TaskId) -> Result<TaskRef, ToolError> {
        self.task(id)
            .await?
            .filter(|t| t.company == company)
            .ok_or_else(|| ToolError::NotFound {
                entity: "task",
                id: id.to_string(),
            })
    }

    /// The employee if they exist *in this company* (same rule as [`Org::task_in`]).
    pub async fn employee_in(
        &self,
        company: CompanyId,
        id: EmployeeId,
    ) -> Result<EmployeeRef, ToolError> {
        self.employee(id)
            .await?
            .filter(|e| e.company == company)
            .ok_or_else(|| ToolError::NotFound {
                entity: "employee",
                id: id.to_string(),
            })
    }

    /// Everyone who works in the company now, in hiring order.
    pub async fn colleagues(&self, company: CompanyId) -> Result<Vec<EmployeeId>, ToolError> {
        let rows: Vec<(String,)> = sqlx::query_as(
            "SELECT id FROM employees WHERE company_id = ? AND status <> 'retired' ORDER BY rowid",
        )
        .bind(company.to_string())
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(|(id,)| stored_id(id, "employee")).collect()
    }

    /// Resolve and verify the run's company, employee and task.
    pub async fn run(&self, ctx: &ToolContext) -> Result<RunInfo, ToolError> {
        let company = ctx.company_id.ok_or_else(|| {
            ToolError::PolicyDenied(
                "this run is not bound to a company, so company tools are unavailable".into(),
            )
        })?;
        let employee = self
            .employee(ctx.employee_id)
            .await?
            .filter(|e| e.company == company)
            .ok_or_else(|| {
                ToolError::PolicyDenied(
                    "the calling employee does not belong to this run's company".into(),
                )
            })?;
        let task = match ctx.task_id {
            Some(id) => Some(
                self.task(id)
                    .await?
                    .filter(|t| t.company == company)
                    .ok_or_else(|| {
                        ToolError::PolicyDenied(
                            "this run's task does not belong to this run's company".into(),
                        )
                    })?,
            ),
            None => None,
        };
        Ok(RunInfo {
            company,
            employee,
            task,
        })
    }

    /// `task_id` from the arguments (checked to be in the company), or the run's task.
    pub async fn task_arg(&self, run: &RunInfo, args: &Value) -> Result<TaskRef, ToolError> {
        match opt_id::<TaskId>(args, "task_id", "task_id")? {
            Some(id) => self.task_in(run.company, id).await,
            None => run.require_task().cloned(),
        }
    }
}

// ---- service errors as tool errors ---------------------------------------------------
// Orphan rules forbid `From` impls between two foreign types, hence functions.

pub(crate) fn task_error(e: aai_tasks::TaskError) -> ToolError {
    use aai_tasks::TaskError as E;
    match e {
        E::NotFound { entity, id } => ToolError::NotFound { entity, id },
        // Never confirm that something exists in another company.
        E::CrossCompany(_) => ToolError::NotFound {
            entity: "referenced item",
            id: "(not in this company)".into(),
        },
        E::Invalid(m) => ToolError::InvalidArguments(m),
        E::NotAuthorised(m) => ToolError::PolicyDenied(m),
        E::Storage(s) => ToolError::Storage(s),
        other => ToolError::Execution(other.to_string()),
    }
}

pub(crate) fn comms_error(e: aai_comms::CommsError) -> ToolError {
    use aai_comms::CommsError as E;
    match e {
        E::RateLimited { .. } | E::DuplicateMessage { .. } => ToolError::PolicyDenied(format!(
            "{e}. The message was NOT sent. Do not resend it now; wait, combine what you have to say into fewer messages, or continue other work."
        )),
        E::NotAMember { .. } | E::PermissionDenied(_) => ToolError::PolicyDenied(e.to_string()),
        E::NotFound { entity, id } => ToolError::NotFound { entity, id },
        E::Invalid(m) => ToolError::InvalidArguments(m),
        E::Storage(s) => ToolError::Storage(s),
        other => ToolError::Execution(other.to_string()),
    }
}

pub(crate) fn memory_error(e: aai_memory::MemoryError) -> ToolError {
    use aai_memory::MemoryError as E;
    match e {
        E::Rejected(reason) => {
            ToolError::PolicyDenied(format!("memory rejected: {reason}. Nothing was stored."))
        }
        E::Invalid(m) => ToolError::InvalidArguments(m),
        E::NotFound(id) => ToolError::NotFound {
            entity: "memory",
            id,
        },
        E::Storage(s) => ToolError::Storage(s),
        other => ToolError::Execution(other.to_string()),
    }
}

pub(crate) fn browser_error(e: aai_browser::BrowserError) -> ToolError {
    use aai_browser::BrowserError as E;
    match e {
        E::NoSearchProvider => ToolError::Execution(
            "web search is not available: no search provider is configured in this installation. \
             Ask the owner to configure one (SearXNG or Brave) in settings, or use web_fetch on a URL you already know."
                .into(),
        ),
        E::Blocked { .. }
        | E::DomainDenied { .. }
        | E::RobotsDisallowed { .. }
        | E::BudgetExceeded { .. } => ToolError::PolicyDenied(e.to_string()),
        E::InvalidUrl { .. } | E::Invalid(_) => ToolError::InvalidArguments(e.to_string()),
        E::SessionNotFound(id) => ToolError::NotFound {
            entity: "research session",
            id,
        },
        E::Storage(s) => ToolError::Storage(s),
        E::Timeout { .. }
        | E::HttpStatus { .. }
        | E::Dns { .. }
        | E::Network(_)
        | E::SearchProvider { .. } => ToolError::Network(e.to_string()),
        other => ToolError::Execution(other.to_string()),
    }
}

pub(crate) fn git_error(e: aai_git::GitError) -> ToolError {
    use aai_git::GitError as E;
    match e {
        E::PolicyDenied { operation, report } => ToolError::PolicyDenied(format!(
            "the repository policy refused the {operation}; nothing was changed by it.\n{}",
            crate::git::render_findings(&report)
        )),
        E::NotFound { entity, id } => ToolError::NotFound { entity, id },
        E::Invalid(m) => ToolError::InvalidArguments(m),
        E::RateLimited { .. } | E::Network(_) | E::Server { .. } => {
            ToolError::Network(e.to_string())
        }
        E::Storage(s) => ToolError::Storage(s),
        other => ToolError::Execution(other.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_line_collapses_and_cuts() {
        assert_eq!(one_line("a\n  b\tc", 10), "a b c");
        assert_eq!(one_line("abcdefghijkl", 5), "abcd…");
        assert_eq!(cut("héllo", 5), "héllo");
    }

    #[test]
    fn malformed_ids_are_argument_errors() {
        let err = parse_id::<TaskId>("not-an-id", "task_id").unwrap_err();
        assert_eq!(err.code(), "invalid_arguments");
    }
}
