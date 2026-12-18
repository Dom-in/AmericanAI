//! The install request flow. The app supplies the directory of employees,
//! task creation and notifications; this module decides and records.

use super::store::InstallStore;
use super::{
    Assignee, AssigneeCandidate, AssigneeOption, InstallRecord, InstallRequest, InstallState,
    InstallStatus, RequestedBy, recipe_for,
};
use crate::error::{KitResult, ProjectKitError};
use crate::prereq::{ProbeOutcome, Prober, version_in};
use crate::source::clip;
use aai_core::id::{CompanyId, EmployeeId, TaskId};
use aai_storage::Db;
use async_trait::async_trait;
use chrono::{DateTime, Duration, Utc};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::sync::Arc;

/// How long the owner's click pre-approves the recipe command.
pub const PREAPPROVAL_MINUTES: i64 = 30;

/// Employees of a company, as the organisation knows them.
#[async_trait]
pub trait AssigneeDirectory: Send + Sync {
    async fn candidates(&self, company: CompanyId) -> KitResult<Vec<AssigneeCandidate>>;
}

/// Creates the install task for an employee.
#[async_trait]
pub trait InstallTaskSink: Send + Sync {
    async fn create_install_task(
        &self,
        company: CompanyId,
        employee: EmployeeId,
        title: &str,
        body: &str,
    ) -> KitResult<TaskId>;
}

/// Posts the final result as an activity/notification (the popup may be hidden).
#[async_trait]
pub trait InstallNotifier: Send + Sync {
    async fn install_finished(&self, record: &InstallRecord) -> KitResult<()>;
}

/// The result of matching a command against the pre-approvals.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PreapprovalUse {
    /// No pre-approval covers this command: normal approval applies.
    None,
    /// Run it once without holding for approval; the request is now `installing`.
    Approved(Box<InstallRecord>),
    /// It matched an expired pre-approval: normal approval applies; tell the owner why.
    Expired(String),
}

/// The exact command line of `shell.run` arguments, or `None` when they are
/// not a plain program-and-arguments call.
pub fn command_line_of(args: &Value) -> Option<String> {
    if args.get("command").is_some() || args.get("cwd").is_some() {
        return None;
    }
    let program = args.get("program")?.as_str()?;
    let rest: Vec<&str> = match args.get("args") {
        None => Vec::new(),
        Some(a) => a
            .as_array()?
            .iter()
            .map(Value::as_str)
            .collect::<Option<_>>()?,
    };
    Some(
        std::iter::once(program)
            .chain(rest)
            .collect::<Vec<_>>()
            .join(" "),
    )
}

pub fn command_sha256(command: &str) -> String {
    Sha256::digest(command.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

#[derive(Clone)]
pub struct InstallService {
    store: InstallStore,
    directory: Arc<dyn AssigneeDirectory>,
    tasks: Arc<dyn InstallTaskSink>,
    notifier: Arc<dyn InstallNotifier>,
}

impl InstallService {
    pub fn new(
        db: &Db,
        directory: Arc<dyn AssigneeDirectory>,
        tasks: Arc<dyn InstallTaskSink>,
        notifier: Arc<dyn InstallNotifier>,
    ) -> Self {
        Self {
            store: InstallStore::new(db.pool().clone()),
            directory,
            tasks,
            notifier,
        }
    }

    /// "Who installs it": the company's employees, with who cannot and why.
    pub async fn list_assignees(&self, company: CompanyId) -> KitResult<Vec<AssigneeOption>> {
        let mut out: Vec<AssigneeOption> = self
            .directory
            .candidates(company)
            .await?
            .into_iter()
            .map(Into::into)
            .collect();
        out.sort_by(|a, b| b.is_boss.cmp(&a.is_boss).then(a.name.cmp(&b.name)));
        Ok(out)
    }

    /// Download clicked by `actor`: record the request and give the task to the
    /// chosen employee (default: the boss). Installs nothing itself.
    pub async fn request_install(
        &self,
        prereq_id: &str,
        company: CompanyId,
        assignee: Assignee,
        accept_licence: bool,
        actor: &aai_security::Actor,
        now: DateTime<Utc>,
    ) -> KitResult<InstallRequest> {
        let actor = RequestedBy::from_actor(actor, "ask for an install")?;
        let recipe = recipe_for(prereq_id).ok_or_else(|| {
            ProjectKitError::Invalid(format!("there is no install recipe for {prereq_id:?}"))
        })?;
        let options = self.list_assignees(company).await?;
        let chosen = match &assignee {
            Assignee::Boss => options.iter().find(|o| o.is_boss).ok_or_else(|| {
                ProjectKitError::Invalid("the company has no boss to ask; pick an employee".into())
            })?,
            Assignee::Employee { employee_id } => options
                .iter()
                .find(|o| o.employee_id == *employee_id)
                .ok_or_else(|| {
                    ProjectKitError::NotFound(format!("employee {employee_id} in this company"))
                })?,
        };
        if !chosen.can_install {
            return Err(ProjectKitError::NotAuthorised(format!(
                "{} cannot install it: {}",
                chosen.name,
                chosen.reason.as_deref().unwrap_or("not allowed")
            )));
        }
        let command = recipe.command(accept_licence);
        let record = InstallRecord {
            id: uuid::Uuid::now_v7(),
            prereq_id: prereq_id.to_string(),
            recipe_id: recipe.id.into(),
            package: recipe.package.into(),
            company_id: company,
            assignee: assignee.clone(),
            assigned_employee_id: chosen.employee_id,
            assignee_name: chosen.name.clone(),
            task_id: None,
            command_sha256: command_sha256(&command),
            command: command.clone(),
            accept_licence,
            requested_by: actor,
            requested_at: now,
            preapproval_expires_at: now + Duration::minutes(PREAPPROVAL_MINUTES),
            preapproval_used_at: None,
            state: InstallState::Waiting,
            exit_code: None,
            version: None,
            error: None,
            details: None,
            updated_at: now,
            finished_at: None,
        };
        self.store.insert(&record).await?;
        let title = format!("Install {} using recipe {}", recipe.name, recipe.id);
        let body = format!(
            "The owner asked you to install {name} ({what}), published by {publisher}.\n\n\
             1. Run exactly this command with the command tool, as a program with arguments and no shell:\n   {command}\n\
             The owner approved this one command once, until {expires} UTC. Any other command needs approval as usual.\n\
             Windows may ask the owner for administrator permission; wait for it, never try to avoid it.\n\
             2. Then run `{verify}` and report the version it prints, or the error.\n\
             Package source: {source}",
            name = recipe.name,
            what = recipe.what,
            publisher = recipe.publisher,
            expires = record.preapproval_expires_at.format("%Y-%m-%d %H:%M"),
            verify = recipe.verify_command(),
            source = recipe.source_url,
        );
        match self
            .tasks
            .create_install_task(company, chosen.employee_id, &title, &body)
            .await
        {
            Ok(task) => self.store.set_task(record.id, task, now).await?,
            Err(e) => {
                let failed = self
                    .store
                    .finish(
                        record.id,
                        InstallState::Failed,
                        None,
                        None,
                        Some(&format!("the task could not be created: {e}")),
                        None,
                        now,
                    )
                    .await?;
                self.notify(&failed).await;
                return Err(e);
            }
        }
        Ok(InstallRequest {
            request_id: record.id,
            prereq_id: prereq_id.into(),
            assignee,
            accept_licence,
            requested_at: now,
        })
    }

    pub async fn status(&self, request: uuid::Uuid) -> KitResult<InstallStatus> {
        Ok(self.store.get(request).await?.status())
    }

    pub async fn record(&self, request: uuid::Uuid) -> KitResult<InstallRecord> {
        self.store.get(request).await
    }

    /// Called by the gatekeeper hook for an employee's `shell.run` call.
    pub async fn use_preapproval(
        &self,
        employee: EmployeeId,
        args: &Value,
        now: DateTime<Utc>,
    ) -> KitResult<PreapprovalUse> {
        let Some(line) = command_line_of(args) else {
            return Ok(PreapprovalUse::None);
        };
        Ok(
            match self
                .store
                .consume(employee, &command_sha256(&line), now)
                .await?
            {
                None => PreapprovalUse::None,
                Some(Ok(rec)) => PreapprovalUse::Approved(Box::new(rec)),
                Some(Err(why)) => PreapprovalUse::Expired(why),
            },
        )
    }

    /// The pre-approved command finished: verify with the recipe's fixed probe
    /// and record the outcome. `output` is the command's output, kept as details.
    pub async fn complete(
        &self,
        request: uuid::Uuid,
        exit_code: Option<i32>,
        output: &str,
        prober: &dyn Prober,
        now: DateTime<Utc>,
    ) -> KitResult<InstallRecord> {
        let rec = self.store.get(request).await?;
        let recipe = recipe_for(&rec.prereq_id)
            .ok_or_else(|| ProjectKitError::Invalid(format!("no recipe for {}", rec.prereq_id)))?;
        let details = clip(
            &format!(
                "exit code: {}\n{}",
                exit_code.map_or("none".into(), |c| c.to_string()),
                output
            ),
            16_000,
        );
        let (state, version, error) = if exit_code != Some(0) {
            (
                InstallState::Failed,
                None,
                Some(format!(
                    "winget exited with {}",
                    exit_code.map_or("no exit code (killed)".into(), |c| c.to_string())
                )),
            )
        } else {
            match prober.probe(recipe.verify.0, recipe.verify.1).await {
                ProbeOutcome::Ran { ok: true, text } => match version_in(&text) {
                    Some(v) => (InstallState::Installed, Some(v), None),
                    None => (
                        InstallState::Failed,
                        None,
                        Some(format!(
                            "{} ran but printed no version",
                            recipe.verify_command()
                        )),
                    ),
                },
                ProbeOutcome::NotFound => (
                    InstallState::Failed,
                    None,
                    Some(format!(
                        "winget reported success, but {} is not visible to AmericanAI yet; restart AmericanAI and it will be checked again",
                        recipe.verify.0
                    )),
                ),
                ProbeOutcome::Ran { text, .. } => (
                    InstallState::Failed,
                    None,
                    Some(format!(
                        "{} failed: {}",
                        recipe.verify_command(),
                        clip(&text, 200)
                    )),
                ),
                ProbeOutcome::Failed(e) => (InstallState::Failed, None, Some(e)),
            }
        };
        let done = self
            .store
            .finish(
                request,
                state,
                exit_code,
                version.as_deref(),
                error.as_deref(),
                Some(&details),
                now,
            )
            .await?;
        self.notify(&done).await;
        Ok(done)
    }

    /// The owner withdrew a request that has not finished.
    pub async fn cancel(
        &self,
        request: uuid::Uuid,
        actor: &aai_security::Actor,
        now: DateTime<Utc>,
    ) -> KitResult<InstallRecord> {
        let actor = RequestedBy::from_actor(actor, "cancel an install")?;
        let done = self
            .store
            .finish(
                request,
                InstallState::Failed,
                None,
                None,
                Some(&format!("cancelled by the owner (user {})", actor.user)),
                None,
                now,
            )
            .await?;
        self.notify(&done).await;
        Ok(done)
    }

    async fn notify(&self, record: &InstallRecord) {
        if let Err(e) = self.notifier.install_finished(record).await {
            // The record is stored; only the notification failed. Say so in the log.
            tracing::warn!(request = %record.id, error = %e, "install result stored but the notification could not be posted");
        }
    }
}
