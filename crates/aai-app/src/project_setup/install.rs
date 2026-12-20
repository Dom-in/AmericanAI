//! The missing-tool popup and the install flow behind it.
//!
//! Installing software needs the owner's explicit approval every time: only
//! a Download click by the signed-in person creates a request, the request
//! is authorised and audited as a package install, and it pre-approves that
//! one exact winget command once, for 30 minutes, for the one employee it is
//! given to. Nothing is ever installed automatically.

use super::path_refresh::refresh_path;
use crate::AppCore;
use aai_core::id::{CompanyId, EmployeeId};
use aai_core::{CoreError, CoreResult};
use aai_projectkit::install::{
    Assignee, AssigneeOption, InstallRecord, InstallRequest, InstallStatus, MissingPrereq,
    PreapprovalUse, merge_missing, missing_prereqs, recipe_for,
};
use aai_security::{Action, Actor, Resource};
use chrono::{DateTime, Utc};
use serde::Serialize;
use serde_json::{Value, json};

/// One missing tool for the popup, with the command that runs when the
/// owner ticks "I accept the licence terms".
#[derive(Debug, Clone, Serialize)]
pub struct MissingPrereqView {
    #[serde(flatten)]
    pub prereq: MissingPrereq,
    pub command_with_licence: Option<String>,
}

fn request_id(s: &str) -> CoreResult<uuid::Uuid> {
    s.parse()
        .map_err(|_| CoreError::Invalid(format!("{s:?} is not an install request id")))
}

impl AppCore {
    /// Tools missing for the detected repositories that have an install
    /// recipe, most needed first. Remembers which company owns the
    /// repository each was missing for.
    pub async fn prereqs_list_missing(&self) -> CoreResult<Vec<MissingPrereqView>> {
        let now = Utc::now();
        let setup = &self.project_setup;
        let mut lists = Vec::new();
        let mut owners: Vec<(String, CompanyId)> = Vec::new();
        for repo in self.git.list_repositories().await? {
            let Some(report) = self.prereqs_for(&repo).await? else {
                continue;
            };
            let missing = missing_prereqs(&report, &setup.dismissals, now)?;
            if let Some(company) = self.repo_company(&repo).await? {
                owners.extend(missing.iter().map(|m| (m.id.clone(), company)));
            }
            lists.push(missing);
        }
        {
            let mut map = setup
                .missing_owner
                .lock()
                .map_err(|_| CoreError::Internal("missing-tool owners poisoned".into()))?;
            map.clear();
            for (id, company) in owners {
                map.entry(id).or_insert(company);
            }
        }
        Ok(merge_missing(lists)
            .into_iter()
            .map(|prereq| MissingPrereqView {
                command_with_licence: recipe_for(&prereq.id).map(|r| r.command(true)),
                prereq,
            })
            .collect())
    }

    fn missing_owner(&self, prereq_id: &str) -> CoreResult<CompanyId> {
        self.project_setup
            .missing_owner
            .lock()
            .map_err(|_| CoreError::Internal("missing-tool owners poisoned".into()))?
            .get(prereq_id)
            .copied()
            .ok_or_else(|| {
                CoreError::Invalid(format!(
                    "{prereq_id} is not missing for any repository of a company; check again"
                ))
            })
    }

    /// "Who installs it": the company's employees, with who cannot and why.
    pub async fn prereqs_list_assignees(&self, prereq_id: &str) -> CoreResult<Vec<AssigneeOption>> {
        let company = self.missing_owner(prereq_id)?;
        Ok(self.project_setup.install.list_assignees(company).await?)
    }

    /// Download clicked: record the request, authorised and audited as a
    /// package install by this person, and give the task to the employee.
    pub async fn prereqs_request_install(
        &self,
        actor: &Actor,
        prereq_id: &str,
        assignee: Assignee,
        accept_licence: bool,
    ) -> CoreResult<InstallRequest> {
        if actor.human().is_none() {
            return Err(CoreError::PermissionDenied(
                "only the signed-in owner can ask for an install".into(),
            ));
        }
        let recipe = recipe_for(prereq_id).ok_or_else(|| {
            CoreError::Invalid(format!("there is no install recipe for {prereq_id:?}"))
        })?;
        let company = self.missing_owner(prereq_id)?;
        self.security
            .require_and_record(
                actor,
                Action::PackageInstall,
                &Resource::Package {
                    name: recipe.package.to_string(),
                },
                json!({ "prereq_id": prereq_id, "recipe": recipe.id,
                        "command": recipe.command(accept_licence),
                        "accept_licence": accept_licence,
                        "company_id": company.to_string(),
                        "assignee": serde_json::to_value(&assignee)
                            .map_err(|e| CoreError::Internal(e.to_string()))? }),
            )
            .await?;
        Ok(self
            .project_setup
            .install
            .request_install(
                prereq_id,
                company,
                assignee,
                accept_licence,
                actor,
                Utc::now(),
            )
            .await?)
    }

    pub async fn prereqs_install_status(&self, request: &str) -> CoreResult<InstallStatus> {
        Ok(self
            .project_setup
            .install
            .status(request_id(request)?)
            .await?)
    }

    /// The owner withdrew a request; it shows as failed, "cancelled by ...".
    pub async fn prereqs_cancel_install(
        &self,
        actor: &Actor,
        request: &str,
    ) -> CoreResult<InstallStatus> {
        let id = request_id(request)?;
        let rec = self
            .project_setup
            .install
            .cancel(id, actor, Utc::now())
            .await?;
        self.record_change(
            actor,
            crate::change_audit::ChangeRecord::new("package.install.cancel", "package")
                .id(&rec.package)
                .company(rec.company_id)
                .details(json!({ "request_id": id.to_string() })),
        )
        .await;
        Ok(rec.status())
    }

    /// "Remind me later" until `until` (at most 30 days; session only).
    pub fn prereqs_dismiss(&self, prereq_id: &str, until: DateTime<Utc>) -> CoreResult<()> {
        Ok(self
            .project_setup
            .dismissals
            .dismiss(prereq_id, until, Utc::now())?)
    }

    /// The publisher's official download page of a prerequisite. Looked up by
    /// id, so the webview can never have any other address opened.
    pub fn prereqs_download_page(&self, prereq_id: &str) -> CoreResult<&'static str> {
        recipe_for(prereq_id)
            .map(|r| r.fallback_url)
            .ok_or_else(|| CoreError::not_found("install recipe", prereq_id))
    }

    /// Open the download page in the default browser. Downloads nothing.
    pub fn prereqs_open_download_page(&self, prereq_id: &str) -> CoreResult<()> {
        let url = self.prereqs_download_page(prereq_id)?;
        open_in_browser(url)
    }

    /// Gatekeeper hook: does an install pre-approval cover this `shell.run`
    /// call by `employee`? `Approved` uses it up (one use).
    pub async fn install_preapproval(
        &self,
        employee: EmployeeId,
        args: &Value,
    ) -> CoreResult<PreapprovalUse> {
        Ok(self
            .project_setup
            .install
            .use_preapproval(employee, args, Utc::now())
            .await?)
    }

    /// The pre-approved install command finished: refresh PATH from the
    /// registry (so a just-installed tool is found without a restart), verify
    /// with the recipe's fixed probe and record the outcome.
    pub async fn install_complete(
        &self,
        request: uuid::Uuid,
        exit_code: Option<i32>,
        output: &str,
    ) -> CoreResult<InstallRecord> {
        if exit_code == Some(0)
            && let Err(e) = refresh_path().await
        {
            tracing::warn!(error = %e, "PATH could not be refreshed after an install; the check may ask for a restart");
        }
        Ok(self
            .project_setup
            .install
            .complete(
                request,
                exit_code,
                output,
                self.project_setup.prober.as_ref(),
                Utc::now(),
            )
            .await?)
    }
}

#[cfg(windows)]
pub(crate) fn open_in_browser(url: &str) -> CoreResult<()> {
    if !url.starts_with("https://") {
        return Err(CoreError::Invalid("only https pages are opened".into()));
    }
    let root = std::env::var_os("SystemRoot")
        .ok_or_else(|| CoreError::Internal("SystemRoot is not set".into()))?;
    // explorer.exe hands an https URL to the default browser and returns at
    // once. Its exit code is not meaningful (it is often 1 on success), so
    // only a failure to start it is reported.
    std::process::Command::new(std::path::Path::new(&root).join("explorer.exe"))
        .arg(url)
        .status()
        .map_err(|e| CoreError::Internal(format!("the browser could not be opened: {e}")))?;
    Ok(())
}

#[cfg(not(windows))]
pub(crate) fn open_in_browser(url: &str) -> CoreResult<()> {
    Err(CoreError::Invalid(format!(
        "opening a browser is only supported on Windows; open {url} yourself"
    )))
}
