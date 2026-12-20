//! Helper apps (Claude Code, Codex CLI, Git): the owner's click installs or
//! updates one, through `aai_projectkit::helper`.
//!
//! Every install is authorised as a package install by the signed-in person,
//! bound to the command they saw, audited when it starts and when it ends,
//! and ended by the emergency stop. Employees cannot reach this: it is not a
//! tool, and an actor that is not a person is refused.

use crate::AppCore;
use crate::change_audit::ChangeRecord;
use crate::project_setup::install::open_in_browser;
use crate::project_setup::path_refresh::refresh_path;
use aai_core::{CoreError, CoreResult};
use aai_projectkit::helper::{HelperHost, PendingJob, helper_app};
use aai_security::{Action, Actor, Resource};
use async_trait::async_trait;
use serde::Deserialize;
use serde_json::json;

pub use aai_projectkit::helper::{HelperAction, HelperAppView, HelperJob, HelperService};

/// The real computer.
pub(crate) struct ThisComputer;

#[async_trait]
impl HelperHost for ThisComputer {
    async fn refresh_path(&self) {
        if let Err(e) = refresh_path().await {
            tracing::warn!(error = %e, "PATH could not be refreshed after a helper app was installed; it may need a restart to be found");
        }
    }
}

/// A page of a helper app, by name: the webview never sends an address.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HelperPage {
    Official,
    Terms,
}

impl AppCore {
    /// Install or update a helper app, after the owner saw and agreed to
    /// exactly this command (`consent` is the value shown with it). Returns
    /// once it has started; follow it with [`HelperService::job`].
    pub async fn helper_app_start(
        &self,
        actor: &Actor,
        app_id: &str,
        action: HelperAction,
        consent: &str,
    ) -> CoreResult<HelperJob> {
        let app = helper_app(app_id).ok_or_else(|| CoreError::not_found("helper app", app_id))?;
        if self.is_stopped() {
            return Err(CoreError::Conflict(
                "the emergency stop is on; release it before installing anything".into(),
            ));
        }
        let pending = self
            .helper_apps
            .begin(actor, app_id, action, consent)
            .await?;
        // Refused here, the job is dropped unrun and nothing has happened.
        self.security
            .require_and_record(
                actor,
                Action::PackageInstall,
                &Resource::Package {
                    name: app.package.to_string(),
                },
                json!({ "helper_app": app.id, "action": action,
                        "command": app.command(action), "terms": app.terms_url,
                        "job_id": pending.job().id.to_string() }),
            )
            .await?;
        // The stop may have been engaged while the click was being checked.
        if self.is_stopped() {
            self.helper_apps.stop_all();
        }
        let job = pending.job().clone();
        let core = self.clone();
        let actor = actor.clone();
        tokio::spawn(async move { core.helper_app_run(&actor, pending).await });
        Ok(job)
    }

    async fn helper_app_run(&self, actor: &Actor, pending: PendingJob) {
        let done = self.helper_apps.run(pending).await;
        tracing::info!(app = done.app_id, state = ?done.state, failure = ?done.failure, "helper app job ended");
        self.record_change(
            actor,
            ChangeRecord::new("package.install.result", "package")
                .id(done.app_id)
                .details(
                    json!({ "job_id": done.id.to_string(), "action": done.action,
                                 "state": done.state, "version": done.version,
                                 "failure": done.failure }),
                ),
        )
        .await;
    }

    /// The owner stopped a running install.
    pub async fn helper_app_cancel(&self, actor: &Actor, job: &str) -> CoreResult<()> {
        if actor.human().is_none() {
            return Err(CoreError::PermissionDenied(
                "only the signed-in owner can stop an install".into(),
            ));
        }
        let id: uuid::Uuid = job
            .parse()
            .map_err(|_| CoreError::Invalid(format!("{job:?} is not an install id")))?;
        self.helper_apps.cancel(id)?;
        self.record_change(
            actor,
            ChangeRecord::new("package.install.cancel", "package").id(id),
        )
        .await;
        Ok(())
    }

    /// Open the publisher's page or terms in the default browser.
    pub fn helper_app_open_page(&self, app_id: &str, page: HelperPage) -> CoreResult<()> {
        let app = helper_app(app_id).ok_or_else(|| CoreError::not_found("helper app", app_id))?;
        open_in_browser(match page {
            HelperPage::Official => app.official_url,
            HelperPage::Terms => app.terms_url,
        })
    }
}
