//! "Only when something changed": a scheduled automation first looks, without
//! a model, whether a page, a feed, a file, a folder or a repository changed.
//! Its task is created only then, and says what changed.
//!
//! The engine (`aai_automation::precheck`) decides when a check runs, records
//! it, waits after a failed one and remembers what was seen. This module does
//! the looking ([`read`]) and the comparing ([`look`]).
//!
//! * **Whose eyes.** A look uses the assigned employee's own tools, through
//!   the same gatekeeper with the permissions they hold at that moment, the
//!   company's approval policy and the same protection against private
//!   network addresses. What they may not read, or would have to ask for, is
//!   a failed check.
//! * **The first look** is made while the choice is saved, so a wrong address
//!   is noticed at once. What is there then counts as seen. An automation
//!   that has nothing to compare with looks once and does nothing else.
//! * **What is kept** is the last look only, without anything that looks like
//!   a password or key.

mod feed;
mod look;
mod read;
mod source;

pub use source::{CheckProblem, CheckSource};

use super::{automation_action, automation_resource};
use crate::AppCore;
use aai_automation::health::CheckOutcome;
use aai_automation::{
    CheckOutput, CheckProbe, ProbeContext, ProbeFindings, StepKind, StepRun, StepStatus, Trigger,
    Workflow, WorkflowId, WorkflowSpec,
};
use aai_core::id::{CompanyId, EmployeeId, RunId};
use aai_core::{CoreError, CoreResult};
use aai_git::RepositoryId;
use aai_security::Actor;
use aai_storage::sqlx::{self, Row, SqlitePool};
use aai_storage::ts;
use async_trait::async_trait;
use chrono::{DateTime, Duration, Utc};
use look::{Compared, Seen, item};
use read::Looker;
use serde::Serialize;
use serde_json::{Value, json};
use std::sync::{Arc, OnceLock};

/// Longest a check may take: longer than the tools it uses allow themselves.
pub(crate) const CHECK_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(90);
/// Files and folders offered to choose from.
const MAX_OFFERED: usize = 300;

/// How a check went.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CheckResult {
    /// There was nothing to compare with yet; what is there now was recorded.
    FirstLook,
    NothingNew,
    Changed,
    Failed,
}

/// One check, as the history shows it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CheckRunView {
    pub result: CheckResult,
    pub checked_at: Option<DateTime<Utc>>,
    pub problem: Option<CheckProblem>,
    /// What exactly went wrong, in English.
    pub detail: Option<String>,
}

/// What an automation watches and how the last check went.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CheckView {
    pub source: CheckSource,
    /// `owner/name` of a watched repository that is still connected.
    pub repository: Option<String>,
    /// `None`: not checked yet since it was saved.
    pub last: Option<CheckRunView>,
    /// After a failed check: not tried again before this time.
    pub not_before: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CheckRepository {
    pub id: RepositoryId,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CheckFile {
    pub path: String,
    pub folder: bool,
}

/// What a company's automations can watch, to choose from.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CheckChoices {
    pub repositories: Vec<CheckRepository>,
    /// In the company's work folder; the first ones only when there are many.
    pub files: Vec<CheckFile>,
    pub more_files: bool,
}

/// The employee a scheduled automation gives its task to. `None`: it is not
/// of that kind, so there is nobody to look, or no reason to look first.
pub(super) fn assignee(spec: &WorkflowSpec) -> Option<EmployeeId> {
    matches!(spec.trigger, Trigger::Schedule { .. })
        .then(|| task_for(spec))
        .flatten()
}

/// The employee an automation gives a new task to.
pub(super) fn task_for(spec: &WorkflowSpec) -> Option<EmployeeId> {
    spec.steps.iter().find_map(|s| match &s.kind {
        StepKind::Action { action, .. } if action.kind == "task.create" => {
            ["assignee_id", "employee_id"]
                .iter()
                .find_map(|k| action.params[*k].as_str()?.parse().ok())
        }
        _ => None,
    })
}

/// The stored text of looks (migration `0133_automation_checks.sql`).
#[derive(Clone)]
struct Snapshots(SqlitePool);

impl Snapshots {
    async fn get(&self, wf: WorkflowId, hash: &str) -> CoreResult<Option<String>> {
        let row = sqlx::query(
            "SELECT content FROM automation_check_snapshots WHERE workflow_id = ? AND hash = ?",
        )
        .bind(wf.to_string())
        .bind(hash)
        .fetch_optional(&self.0)
        .await
        .map_err(aai_storage::StorageError::from)?;
        Ok(row.map(|r| r.get("content")))
    }

    /// Keep a look, and drop those neither it nor `current` refers to. Recent
    /// ones stay: the run that made them may not have finished.
    async fn put(
        &self,
        wf: WorkflowId,
        look: &Compared,
        current: Option<&Seen>,
        now: DateTime<Utc>,
    ) -> CoreResult<()> {
        let mut tx = aai_storage::begin_write(&self.0)
            .await
            .map_err(aai_storage::StorageError::from)?;
        sqlx::query(
            "INSERT INTO automation_check_snapshots (workflow_id, hash, content, created_at) VALUES (?, ?, ?, ?)
             ON CONFLICT(workflow_id, hash) DO UPDATE SET created_at = excluded.created_at",
        )
        .bind(wf.to_string())
        .bind(&look.seen.hash)
        .bind(&look.stored)
        .bind(ts(now))
        .execute(&mut *tx)
        .await
        .map_err(aai_storage::StorageError::from)?;
        sqlx::query(
            "DELETE FROM automation_check_snapshots WHERE workflow_id = ? AND hash <> ? AND hash <> ? AND created_at < ?",
        )
        .bind(wf.to_string())
        .bind(&look.seen.hash)
        .bind(current.map_or("", |c| c.hash.as_str()))
        .bind(ts(now - Duration::days(1)))
        .execute(&mut *tx)
        .await
        .map_err(aai_storage::StorageError::from)?;
        tx.commit().await.map_err(aai_storage::StorageError::from)?;
        Ok(())
    }

    async fn forget(&self, wf: WorkflowId) -> CoreResult<()> {
        sqlx::query("DELETE FROM automation_check_snapshots WHERE workflow_id = ?")
            .bind(wf.to_string())
            .execute(&self.0)
            .await
            .map_err(aai_storage::StorageError::from)?;
        Ok(())
    }
}

/// The engine's [`CheckProbe`]. Like the work starter it is built before the
/// core it needs, and bound afterwards.
#[derive(Clone, Default)]
pub(crate) struct LateChecks {
    core: Arc<OnceLock<AppCore>>,
}

impl LateChecks {
    pub(crate) fn bind(&self, core: AppCore) {
        if self.core.set(core).is_err() {
            tracing::warn!("automation checks bound twice; the first binding is kept");
        }
    }
}

#[async_trait]
impl CheckProbe for LateChecks {
    async fn probe(
        &self,
        kind: &str,
        params: &Value,
        cursor: Option<&Value>,
        ctx: &ProbeContext,
    ) -> Result<ProbeFindings, String> {
        let Some(core) = self.core.get() else {
            return Err("the application is still starting".into());
        };
        let source = CheckSource::from_probe(kind, params)
            .ok_or_else(|| format!("this version cannot check '{kind}'"))?;
        core.check_now(&source, cursor, ctx).await
    }
}

/// What is watched, in a few words for the employee.
fn label(source: &CheckSource) -> String {
    match source {
        CheckSource::Web { url } => url.clone(),
        CheckSource::Path { path } if path == "." => "the company's work folder".into(),
        CheckSource::Path { path } => path.clone(),
        CheckSource::Repository { .. } => "the repository".into(),
    }
}

impl AppCore {
    fn check_snapshots(&self) -> Snapshots {
        Snapshots(self.db.pool().clone())
    }

    /// One check of an automation: look, compare, keep the look.
    async fn check_now(
        &self,
        source: &CheckSource,
        cursor: Option<&Value>,
        ctx: &ProbeContext,
    ) -> Result<ProbeFindings, String> {
        let other = |e: CoreError| CheckProblem::Other.because(&e.to_string());
        let wf = self
            .automation
            .get(ctx.workflow_id)
            .await
            .map_err(|e| other(e.into()))?;
        let nobody = || CheckProblem::NoEmployee.because("");
        let who = Looker {
            id: RunId(ctx.run_id.as_uuid()),
            employee: assignee(&wf.spec).ok_or_else(nobody)?,
            company: ctx.company.ok_or_else(nobody)?,
        };
        let look = self.look_at(who, source).await?;
        let digest = source.digest();
        let seen: Option<Seen> = cursor.and_then(|c| serde_json::from_value(c.clone()).ok());
        // A run that began before the choice was changed still looks at the
        // old thing. It has nothing to compare with, and must not leave its
        // look behind for the new one.
        if seen.as_ref().is_some_and(|s| s.source != digest) {
            return Ok(ProbeFindings {
                first_look: true,
                ..ProbeFindings::default()
            });
        }
        let snapshots = self.check_snapshots();
        let before = match &seen {
            Some(s) => snapshots.get(wf.id, &s.hash).await.map_err(other)?,
            None => None,
        };
        let compared = look.compare(&digest, seen.as_ref().map(|s| (s, before.as_deref())));
        snapshots
            .put(wf.id, &compared, seen.as_ref(), self.automation.now())
            .await
            .map_err(other)?;
        Ok(ProbeFindings {
            first_look: seen.is_none(),
            items: compared
                .change
                .iter()
                .map(|c| item(&label(source), c))
                .collect(),
            cursor: Some(json!(compared.seen)),
        })
    }

    /// A first look for a choice that is being saved. An error changes
    /// nothing and says what to do about the address, file or permission.
    pub(super) async fn first_look(
        &self,
        company: CompanyId,
        employee: Option<EmployeeId>,
        source: &CheckSource,
    ) -> CoreResult<FirstLook> {
        let source = source.cleaned().map_err(CoreError::Invalid)?;
        let employee = employee.ok_or_else(|| {
            CoreError::Invalid(
                "choose who does the work: the check uses what that employee may read".into(),
            )
        })?;
        let who = Looker {
            id: RunId::new(),
            employee,
            company,
        };
        let look = tokio::time::timeout(CHECK_TIMEOUT, self.look_at(who, &source))
            .await
            .unwrap_or_else(|_| Err(CheckProblem::Unreachable.because("it took too long")))
            .map_err(|e| CoreError::Invalid(format!("the first check did not work: {e}")))?;
        Ok(FirstLook {
            compared: look.compare(&source.digest(), None),
            source,
        })
    }

    /// Give a new automation its first look to compare with.
    pub(super) async fn keep_first_look(
        &self,
        id: WorkflowId,
        first: &FirstLook,
    ) -> CoreResult<()> {
        self.check_snapshots()
            .put(id, &first.compared, None, self.automation.now())
            .await?;
        self.automation
            .set_check_baseline(id, &json!(first.compared.seen))
            .await?;
        Ok(())
    }

    /// Look for changes before this automation starts its work (`Some`), or
    /// do the work every time (`None`). Authorised and audited like any
    /// change to an automation. Runs already started keep what they had.
    pub async fn automation_check_set(
        &self,
        actor: &Actor,
        id: WorkflowId,
        source: Option<&CheckSource>,
    ) -> CoreResult<Workflow> {
        let wf = self.automation.get(id).await?;
        let company = wf.spec.company;
        self.security
            .require(
                actor,
                automation_action(company),
                &automation_resource(company),
            )
            .await?;
        let first = match source {
            None => None,
            Some(source) => {
                let (Some(company), Some(employee)) = (company, assignee(&wf.spec)) else {
                    return Err(CoreError::Invalid(
                        "only an automation that gives an employee a task on a schedule can look for changes first".into(),
                    ));
                };
                Some(self.first_look(company, Some(employee), source).await?)
            }
        };
        self.security
            .require_and_record(
                actor,
                automation_action(company),
                &automation_resource(company),
                json!({
                    "automation": "check_set",
                    "workflow_id": id.to_string(),
                    "source": first.as_ref().map(|f| &f.source),
                }),
            )
            .await?;
        let outcome = self.save_check(id, first.as_ref()).await;
        self.audit_automation_failure(actor, company, "check_set", &outcome)
            .await;
        outcome
    }

    async fn save_check(&self, id: WorkflowId, first: Option<&FirstLook>) -> CoreResult<Workflow> {
        if let Some(f) = first {
            // Kept before the definition refers to it.
            let current = self.automation.get(id).await?;
            if current.spec.pre_check.as_ref() != Some(&f.source.pre_check()) {
                self.check_snapshots()
                    .put(id, &f.compared, None, self.automation.now())
                    .await?;
            }
        }
        let wf = self
            .automation
            .set_pre_check(
                id,
                first.map(|f| f.source.pre_check()),
                first.map(|f| json!(f.compared.seen)),
            )
            .await?;
        if first.is_none() {
            self.check_snapshots().forget(id).await?;
        }
        Ok(wf)
    }

    /// Forget what a deleted automation saw.
    pub(super) async fn forget_looks(&self, id: WorkflowId) -> CoreResult<()> {
        self.check_snapshots().forget(id).await
    }

    /// What this company's automations can watch. Asks for the same right as
    /// saving the choice, since it shows the company's files.
    pub async fn automation_check_choices(
        &self,
        actor: &Actor,
        company: CompanyId,
    ) -> CoreResult<CheckChoices> {
        self.security
            .require(
                actor,
                automation_action(Some(company)),
                &automation_resource(Some(company)),
            )
            .await?;
        self.org.get_company(company).await?;
        let repositories = self
            .git
            .list_company_repositories(company)
            .await?
            .into_iter()
            .filter(|r| r.account_id.is_some())
            .map(|r| CheckRepository {
                id: r.id,
                name: r.full_name(),
            })
            .collect();
        let root = aai_workforce::company_workspace(&self.workspaces, Some(company));
        let (files, more_files) = tokio::task::spawn_blocking(move || offered_files(&root))
            .await
            .map_err(|e| CoreError::Internal(format!("could not list the work folder: {e}")))??;
        Ok(CheckChoices {
            repositories,
            files,
            more_files,
        })
    }

    pub(super) async fn check_view(&self, wf: &Workflow) -> CoreResult<Option<CheckView>> {
        let Some(source) = wf.spec.pre_check.as_ref().and_then(CheckSource::of) else {
            return Ok(None);
        };
        let state = self.automation.health(wf.id).await?.check;
        let repository = match (&source, wf.spec.company) {
            (CheckSource::Repository { repository_id }, Some(company)) => self
                .git
                .list_company_repositories(company)
                .await?
                .into_iter()
                .find(|r| r.id == *repository_id)
                .map(|r| r.full_name()),
            _ => None,
        };
        Ok(Some(CheckView {
            source,
            repository,
            not_before: state
                .as_ref()
                .and_then(|s| s.backoff_until)
                .filter(|t| *t > self.automation.now()),
            last: state.and_then(|s| {
                let result = match s.last_outcome? {
                    CheckOutcome::Found => CheckResult::Changed,
                    CheckOutcome::NothingNew => CheckResult::NothingNew,
                    CheckOutcome::Failed => CheckResult::Failed,
                };
                Some(CheckRunView {
                    result,
                    checked_at: s.last_checked_at,
                    problem: s.last_error.as_deref().map(CheckProblem::of),
                    detail: s.last_error,
                })
            }),
        }))
    }
}

/// A source with the look the next one is compared with.
pub(super) struct FirstLook {
    pub source: CheckSource,
    compared: Compared,
}

/// How a run's check went, from its record; `None` while it is running.
pub(super) fn run_view(step: &StepRun) -> Option<CheckRunView> {
    if let Some(output) = &step.output {
        let output: CheckOutput = serde_json::from_value(output.clone()).ok()?;
        return Some(CheckRunView {
            result: match (output.found, output.first_look) {
                (true, _) => CheckResult::Changed,
                (false, true) => CheckResult::FirstLook,
                (false, false) => CheckResult::NothingNew,
            },
            checked_at: Some(output.checked_at),
            problem: None,
            detail: None,
        });
    }
    (step.status == StepStatus::Failed).then(|| CheckRunView {
        result: CheckResult::Failed,
        checked_at: step.finished_at,
        problem: step.error.as_deref().map(CheckProblem::of),
        detail: step.error.as_deref().map(|e| {
            e.strip_prefix("pre-check failed: ")
                .unwrap_or(e)
                .to_string()
        }),
    })
}

/// Names in the work folder, without generated and hidden things.
fn offered_files(root: &std::path::Path) -> CoreResult<(Vec<CheckFile>, bool)> {
    use aai_tools::builtin::ignore::{EntryKind, IgnoreRules, walk};
    use std::ops::ControlFlow;
    if !root.is_dir() {
        // Nobody worked there yet.
        return Ok((Vec::new(), false));
    }
    let workspace = aai_tools::Workspace::new(root)?;
    let start = workspace.resolve(".")?;
    let rules = IgnoreRules::load(workspace.root())?;
    let mut files = Vec::new();
    let mut more = false;
    walk(&workspace, &start, &rules, true, &mut |e| {
        if files.len() >= MAX_OFFERED {
            more = true;
            return ControlFlow::Break(());
        }
        if e.kind != EntryKind::Link {
            files.push(CheckFile {
                path: e.rel,
                folder: e.kind == EntryKind::Dir,
            });
        }
        ControlFlow::Continue(())
    })?;
    files.sort_by(|a, b| a.path.cmp(&b.path));
    Ok((files, more))
}
