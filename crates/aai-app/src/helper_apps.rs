//! Helper apps (Claude Code, Codex CLI, Git and the project tools): the
//! owner's click installs or updates one, through `aai_projectkit::helper`.
//!
//! Every install is authorised as a package install by the signed-in person,
//! bound to the command they saw, audited when it starts and when it ends,
//! and ended by the emergency stop. Employees cannot reach this: it is not a
//! tool, and an actor that is not a person is refused.
//!
//! An update replaces files that running work may be using. It is refused
//! while anything works or signs in, and while it runs, tasks wait to start and
//! program chats, repository actions and sign-ins are refused with the reason.
//! So is every Git command while Git itself is updated, whoever wants it.

use crate::AppCore;
use crate::change_audit::ChangeRecord;
use crate::project_setup::install::open_in_browser;
use crate::project_setup::path_refresh::refresh_path;
use aai_core::{CoreError, CoreResult};
use aai_git::GitHold;
use aai_projectkit::helper::{HelperHost, PendingJob, Scope, helper_app};
use aai_security::{Action, Actor, Resource};
use async_trait::async_trait;
use serde::Deserialize;
use serde_json::json;
use std::time::Duration;
use tokio::sync::OwnedRwLockWriteGuard;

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
        let update = action == HelperAction::Update;
        // Taken before looking, so no task starts between the look and the end.
        let no_starts = if update {
            Some(self.work.program_updates.clone().write_owned().await)
        } else {
            None
        };
        if update {
            self.require_nothing_working(app.name)?;
        }
        let no_git = if update && app.id == "git" {
            Some(self.hold_git().await?)
        } else {
            None
        };
        let pending = self
            .helper_apps
            .begin(actor, app_id, action, consent)
            .await?;
        // Again, now that chats and repository actions see the update coming.
        if update {
            self.require_nothing_working(app.name)?;
        }
        // Refused here, the job is dropped unrun and nothing has happened.
        self.security
            .require_and_record(
                actor,
                Action::PackageInstall,
                &Resource::Package {
                    name: app.package.to_string(),
                },
                json!({ "helper_app": app.id, "action": action,
                        "command": app.command(action, pending.job().scope),
                        "asks_windows_for_admin": pending.job().scope == Scope::Everyone,
                        "terms": app.terms_url,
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
        let kept_out = (no_starts, no_git);
        tokio::spawn(async move { core.helper_app_run(&actor, pending, kept_out).await });
        Ok(job)
    }

    /// `Err` with the reason while work is running that an update could break.
    fn require_nothing_working(&self, app: &str) -> CoreResult<()> {
        let mut running = Vec::new();
        if !self.work_running().is_empty() || self.ext_agents.any_running() {
            running.push("an employee is working");
        }
        if self.active_turns() > 0 {
            running.push("a chat reply is being written");
        }
        if self.repo_action_runs.any() {
            running.push("a repository action is running");
        }
        if running.is_empty() {
            if self.ext_agents.any_sign_in() {
                return Err(CoreError::Conflict(format!(
                    "{app} was not updated, because a sign-in is running; finish or cancel it first"
                )));
            }
            return Ok(());
        }
        Err(CoreError::Conflict(format!(
            "{app} was not updated, because {}; update it when that has finished",
            running.join(" and ")
        )))
    }

    /// Keep Git commands out while Git is updated. A short one that runs now,
    /// such as a look at a repository, is waited for.
    async fn hold_git(&self) -> CoreResult<GitHold> {
        for _ in 0..50 {
            if let Some(hold) = self.git.cli().gate().try_hold() {
                return Ok(hold);
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        Err(CoreError::Conflict(
            "Git was not updated, because a Git command is running; update it when that has finished"
                .into(),
        ))
    }

    /// `Err` with the reason while a program that work may need is replaced.
    pub(crate) fn require_no_program_update(&self) -> CoreResult<()> {
        match self.helper_apps.updating() {
            None => Ok(()),
            Some(app) => Err(CoreError::Conflict(format!(
                "{app} is being updated; try again when that has finished"
            ))),
        }
    }

    async fn helper_app_run(
        &self,
        actor: &Actor,
        pending: PendingJob,
        kept_out: (Option<OwnedRwLockWriteGuard<()>>, Option<GitHold>),
    ) {
        let done = self.helper_apps.run(pending).await;
        drop(kept_out);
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::conversations::ConversationId;
    use aai_core::id::TaskId;
    use aai_projectkit::helper::{HelperJobState, HostRun};
    use aai_tools::CancellationToken;
    use std::path::{Path, PathBuf};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    /// Git is installed for everyone and old; an update runs until stopped,
    /// and its installer until `installing` is false.
    #[derive(Default)]
    struct OldGit {
        installing: AtomicBool,
    }

    #[async_trait]
    impl HelperHost for OldGit {
        fn find(&self, program: &str) -> Option<PathBuf> {
            match program {
                "winget" => Some("winget".into()),
                "git" => Some("C:/Program Files/Git/cmd/git.exe".into()),
                _ => None,
            }
        }

        async fn run(
            &self,
            _program: &Path,
            args: Vec<String>,
            _timeout: Duration,
            cancel: &CancellationToken,
        ) -> HostRun {
            let text = match args[0].as_str() {
                "--version" => "git version 2.55.0.windows.1",
                "show" => "Version\n-------\n2.56.1.2\n",
                "upgrade" => {
                    cancel.cancelled().await;
                    return HostRun::Cancelled;
                }
                _ => "",
            };
            HostRun::Exited {
                code: Some(0),
                text: text.into(),
            }
        }

        async fn refresh_path(&self) {}

        fn elevated(&self) -> bool {
            false
        }

        fn installer_running(&self, _package: &str) -> bool {
            self.installing.load(Ordering::SeqCst)
        }

        fn unseen_installer_wait(&self) -> Duration {
            Duration::ZERO
        }
    }

    #[tokio::test]
    async fn an_update_and_running_work_keep_out_of_each_others_way() {
        let mut core = AppCore::open_in_memory().await.unwrap();
        let pc = Arc::new(OldGit::default());
        core.helper_apps = HelperService::new(pc.clone());
        let authority = core.security.take_session_authority().unwrap();
        authority.bootstrap_owner("Owner", None).await.unwrap();
        let owner = authority.start_unlocked_session().await.unwrap().0.actor();
        core.helper_apps.check_updates().await;
        let offer = core.helper_apps.view("git").await.unwrap().offer.unwrap();
        assert_eq!(offer.scope, Scope::Everyone);
        let click = || core.helper_app_start(&owner, "git", offer.action, &offer.consent);

        // A reply is being written: refused with the reason, nothing ran.
        let turn = core.turns.register("t", ConversationId::new()).unwrap();
        let refused = click().await.unwrap_err();
        assert!(
            refused
                .to_string()
                .contains("a chat reply is being written"),
            "{refused}"
        );
        assert_eq!(core.helper_apps.job("git").unwrap(), None);
        drop(turn);

        // While it runs, a task waits to start and other work is refused.
        let job = click().await.unwrap();
        assert!(core.require_no_program_update().is_err());
        let start = core.start_task_work(TaskId::new());
        tokio::pin!(start);
        let early = tokio::time::timeout(Duration::from_millis(100), &mut start).await;
        assert!(early.is_err(), "the start did not wait: {early:?}");
        let git = CoreError::from(core.git.cli().version().await.unwrap_err());
        assert!(
            matches!(&git, CoreError::Conflict(m) if m.starts_with("Git is being updated")),
            "{git}"
        );

        // Stopped, but Windows' installer goes on: everything still waits,
        // and stopping everything neither waits nor lets the work start.
        pc.installing.store(true, Ordering::SeqCst);
        core.helper_app_cancel(&owner, &job.id.to_string())
            .await
            .unwrap();
        tokio::time::timeout(Duration::from_secs(5), core.set_emergency_stop(true))
            .await
            .expect("the emergency stop waited")
            .unwrap();
        let early = tokio::time::timeout(Duration::from_millis(700), &mut start).await;
        assert!(early.is_err(), "it started beside the installer: {early:?}");
        let state = core.helper_apps.job("git").unwrap().unwrap().state;
        assert_eq!(state, HelperJobState::Finishing);
        assert!(core.require_no_program_update().is_err());
        assert!(core.git.cli().version().await.is_err());
        core.set_emergency_stop(false).await.unwrap();
        pc.installing.store(false, Ordering::SeqCst);

        // It goes on afterwards (and finds that there is no such task).
        assert!(matches!(start.await, Err(CoreError::NotFound { .. })));
        assert!(core.require_no_program_update().is_ok());
        assert!(core.git.cli().gate().try_hold().is_some());
        let ended = core.helper_apps.job("git").unwrap().unwrap();
        assert_eq!(ended.state, HelperJobState::Cancelled);
        assert_eq!(ended.failure, None, "stopped here, not answered with no");
    }

    #[tokio::test]
    async fn an_employee_cannot_start_an_update() {
        let mut core = AppCore::open_in_memory().await.unwrap();
        core.helper_apps = HelperService::new(Arc::new(OldGit::default()));
        core.helper_apps.check_updates().await;
        let offer = core.helper_apps.view("git").await.unwrap().offer.unwrap();
        let refused = core
            .helper_app_start(&Actor::System, "git", offer.action, &offer.consent)
            .await;
        assert!(matches!(refused, Err(CoreError::PermissionDenied(_))));
        assert_eq!(core.helper_apps.job("git").unwrap(), None);
    }
}
