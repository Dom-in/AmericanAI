//! Looks at, installs and updates helper apps. One job at a time: winget
//! cannot run two installs at once.

use super::version::{installed_version, installed_via, published_version, sdk_version};
use super::{
    HELPER_APPS, HelperAction, HelperApp, HelperAppView, HelperFailure, HelperHost, HelperJob,
    HelperJobState, HelperOffer, HostRun, InstalledApp, InstalledVia, Known, Scope, UpdateRoute,
    UpdateState, helper_app, update_route,
};
use crate::error::{KitResult, ProjectKitError};
use crate::prereq::at_least;
use crate::source::clip;
use aai_security::Actor;
use aai_tools::CancellationToken;
use chrono::{DateTime, Utc};
use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

const VERSION_TIMEOUT: Duration = Duration::from_secs(20);
const PUBLISHED_TIMEOUT: Duration = Duration::from_secs(60);
const JOB_TIMEOUT: Duration = Duration::from_secs(30 * 60);
const DETAILS_CHARS: usize = 4_000;
const INSTALLER_POLL: Duration = Duration::from_millis(500);
/// An installer hands over to its unpacked copy, so one look is not enough.
const LOOKS_WITHOUT_INSTALLER: u32 = 4;
/// winget: "no installed package found matching input criteria".
const NOT_INSTALLED: u32 = 0x8A15_0014;

/// What a check found out from winget about one installed app.
#[derive(Clone)]
struct Checked {
    version: String,
    winget: Known,
    at: DateTime<Utc>,
}

type Published = Result<Checked, String>;

#[derive(Default)]
struct Shared {
    /// What the last check found, per app, since the app started.
    published: HashMap<&'static str, Published>,
    jobs: HashMap<&'static str, HelperJob>,
    running: Option<(uuid::Uuid, CancellationToken)>,
    /// The name of the app that is being updated now, not installed anew.
    updating: Option<&'static str>,
}

impl Shared {
    /// Change the job if it is still the app's latest, and free the slot when it ended.
    fn change(&mut self, pending: &PendingJob, change: impl FnOnce(&mut HelperJob)) {
        let Some(job) = self.jobs.get_mut(pending.job.app_id) else {
            return;
        };
        if job.id != pending.job.id {
            return;
        }
        change(job);
        let ended = job.state.is_final();
        if ended
            && self
                .running
                .as_ref()
                .is_some_and(|(id, _)| *id == pending.job.id)
        {
            self.running = None;
            self.updating = None;
        }
    }
}

#[derive(Clone)]
pub struct HelperService {
    host: Arc<dyn HelperHost>,
    shared: Arc<Mutex<Shared>>,
}

/// A job the owner agreed to. Nothing has run yet: [`HelperService::run`]
/// does it. Dropped before its end, it counts as cancelled.
pub struct PendingJob {
    job: HelperJob,
    app: &'static HelperApp,
    /// The version that was there before.
    before: Option<String>,
    cancel: CancellationToken,
    shared: Arc<Mutex<Shared>>,
}

impl PendingJob {
    pub fn job(&self) -> &HelperJob {
        &self.job
    }
}

impl Drop for PendingJob {
    fn drop(&mut self) {
        let shared = self.shared.clone();
        lock(&shared).change(self, |job| {
            if !job.state.is_final() {
                job.state = HelperJobState::Cancelled;
                job.finished_at = Some(Utc::now());
            }
        });
    }
}

/// The maps are consistent between statements, so a panic elsewhere while
/// the lock was held does not make them unusable.
fn lock(shared: &Mutex<Shared>) -> MutexGuard<'_, Shared> {
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}

fn known(id: &str) -> KitResult<&'static HelperApp> {
    helper_app(id).ok_or_else(|| ProjectKitError::NotFound(format!("helper app {id:?}")))
}

impl HelperService {
    pub fn new(host: Arc<dyn HelperHost>) -> Self {
        Self {
            host,
            shared: Arc::default(),
        }
    }

    /// Every helper app as it is on this computer now. Asks the network nothing.
    pub async fn list(&self) -> Vec<HelperAppView> {
        let mut out = Vec::with_capacity(HELPER_APPS.len());
        for app in HELPER_APPS {
            out.push(self.look(app).await);
        }
        out
    }

    pub async fn view(&self, id: &str) -> KitResult<HelperAppView> {
        Ok(self.look(known(id)?).await)
    }

    /// Ask winget which version of each installed app is published.
    /// Installs nothing.
    pub async fn check_updates(&self) -> Vec<HelperAppView> {
        let winget = self.host.find("winget");
        for app in HELPER_APPS {
            let Some(path) = self.host.find(app.program) else {
                continue;
            };
            let found = match &winget {
                None => Err("winget is not available on this computer".to_string()),
                Some(winget) => self.ask_winget(winget, app, &path).await,
            };
            lock(&self.shared).published.insert(app.id, found);
        }
        self.list().await
    }

    async fn ask_winget(&self, winget: &Path, app: &HelperApp, path: &Path) -> Published {
        let ask = async |args| {
            self.host
                .run(winget, args, PUBLISHED_TIMEOUT, &CancellationToken::new())
                .await
        };
        // Only where the answer decides whether there is a button.
        let scope = match installed_via(app.id, path) {
            InstalledVia::User => Some(Scope::User),
            InstalledVia::AllUsers if app.elevates_itself => Some(Scope::Everyone),
            _ => None,
        };
        let known = match scope {
            None => Known::NotAsked,
            Some(scope) => match ask(app.installed_args(scope)).await {
                HostRun::Exited { code: Some(0), .. } => Known::As(scope),
                HostRun::Exited { code: Some(c), .. } if c.cast_unsigned() == NOT_INSTALLED => {
                    Known::No
                }
                other => return Err(format!("winget could not say: {}", describe(&other))),
            },
        };
        Ok(Checked {
            version: read_published(ask(app.versions_args()).await)?,
            winget: known,
            at: Utc::now(),
        })
    }

    async fn look(&self, app: &'static HelperApp) -> HelperAppView {
        let mut installed = self.installed(app).await;
        let winget_available = self.host.find("winget").is_some();
        let (published, job, busy) = {
            let s = lock(&self.shared);
            (
                s.published.get(app.id).cloned(),
                s.jobs.get(app.id).cloned(),
                s.running.is_some(),
            )
        };
        if let (Some(i), Some(Ok(checked))) = (&mut installed, &published) {
            i.update_route = update_route(app, i.via, checked.winget);
        }
        if let Some(i) = &mut installed
            && i.update_route == UpdateRoute::HereAskingWindows
            && self.host.elevated()
        {
            i.update_route = UpdateRoute::StartNormally;
        }
        let update = update_state(installed.as_ref(), published);
        let action = match (&installed, &update) {
            (None, _) if app.install_here => Some((HelperAction::Install, Scope::User)),
            (Some(i), UpdateState::Available { .. }) => {
                i.update_route.scope().map(|s| (HelperAction::Update, s))
            }
            _ => None,
        };
        HelperAppView {
            id: app.id,
            name: app.name,
            publisher: app.publisher,
            package: app.package,
            download_host: app.download_host,
            official_url: app.official_url,
            terms_url: app.terms_url,
            left_out: app.left_out,
            may_ask_admin: app.may_ask_admin,
            signer: app.signer,
            winget_available,
            installed,
            update,
            offer: action
                .filter(|_| winget_available && !busy)
                .map(|(action, scope)| HelperOffer {
                    action,
                    scope,
                    command: app.command(action, scope),
                    consent: app.consent(action, scope),
                }),
            job,
        }
    }

    async fn installed(&self, app: &HelperApp) -> Option<InstalledApp> {
        let path = self.host.find(app.program)?;
        let via = installed_via(app.id, &path);
        let run = self
            .host
            .run(
                &path,
                app.own_version_args(),
                VERSION_TIMEOUT,
                &CancellationToken::new(),
            )
            .await;
        let (version, problem) = match run {
            HostRun::Exited {
                code: Some(0),
                text,
            } if app.sdk_line.is_some() => {
                // No SDK of this line: another one is there, not this one.
                (Some(sdk_version(&text, app.sdk_line?)?), None)
            }
            HostRun::Exited {
                code: Some(0),
                text,
            } => match installed_version(&text) {
                Some(v) => (Some(v), None),
                None => (
                    None,
                    Some(format!("it printed no version: {}", clip(&text, 200))),
                ),
            },
            other => (None, Some(describe(&other))),
        };
        Some(InstalledApp {
            version,
            path,
            via,
            update_route: update_route(app, via, Known::NotAsked),
            problem,
        })
    }

    /// The owner clicked. Checks that a signed-in person agreed to exactly
    /// the command that would run now, and takes the one job slot.
    pub async fn begin(
        &self,
        actor: &Actor,
        id: &str,
        action: HelperAction,
        consent: &str,
    ) -> KitResult<PendingJob> {
        if actor.human().is_none() {
            return Err(ProjectKitError::NotAuthorised(format!(
                "only the owner, signed in, can install a helper app; {} cannot",
                actor.kind().as_str()
            )));
        }
        let app = known(id)?;
        let agreed = [Scope::User, Scope::Everyone]
            .into_iter()
            .find(|s| consent == app.consent(action, *s));
        let Some(scope) = agreed else {
            return Err(ProjectKitError::NotAuthorised(
                "what would be installed is not what was agreed to; look at it again".into(),
            ));
        };
        let view = self.look(app).await;
        if !view.winget_available {
            return Err(ProjectKitError::Invalid(
                "winget is not available on this computer; use the publisher's page".into(),
            ));
        }
        let mut s = lock(&self.shared);
        if s.running.is_some() {
            return Err(ProjectKitError::Conflict(
                "another helper app is being installed; wait for it to finish".into(),
            ));
        }
        if view
            .offer
            .as_ref()
            .is_none_or(|o| o.action != action || o.scope != scope)
        {
            return Err(ProjectKitError::Conflict(format!(
                "{} has changed on this computer; look at it again",
                app.name
            )));
        }
        let job = HelperJob {
            id: uuid::Uuid::now_v7(),
            app_id: app.id,
            action,
            scope,
            state: HelperJobState::Running,
            version: None,
            failure: None,
            details: None,
            started_at: Utc::now(),
            finished_at: None,
        };
        let cancel = CancellationToken::new();
        s.running = Some((job.id, cancel.clone()));
        s.updating = (action == HelperAction::Update).then_some(app.name);
        s.jobs.insert(app.id, job.clone());
        Ok(PendingJob {
            job,
            app,
            before: view.installed.and_then(|i| i.version),
            cancel,
            shared: self.shared.clone(),
        })
    }

    /// Run the job to its end and check the result by starting the program.
    pub async fn run(&self, mut pending: PendingJob) -> HelperJob {
        let run = match self.host.find("winget") {
            Some(winget) => {
                self.host
                    .run(
                        &winget,
                        pending.app.args(pending.job.action, pending.job.scope),
                        JOB_TIMEOUT,
                        &pending.cancel,
                    )
                    .await
            }
            None => HostRun::Failed("winget is no longer available".into()),
        };
        let ended_from_here = matches!(run, HostRun::Cancelled | HostRun::TimedOut);
        let came_after_all = if ended_from_here && pending.job.scope == Scope::Everyone {
            lock(&self.shared).change(&pending, |j| j.state = HelperJobState::Finishing);
            self.installer_gone(pending.app.package).await;
            self.changed_version(&pending).await
        } else {
            None
        };
        let end = match run {
            HostRun::Cancelled => End::Cancelled(came_after_all),
            HostRun::TimedOut => match came_after_all {
                Some(version) => End::Done(version),
                None => End::failed(HelperFailure::TimedOut, describe(&run)),
            },
            HostRun::Exited { code: Some(0), .. } => {
                lock(&self.shared).change(&pending, |j| j.state = HelperJobState::Checking);
                self.host.refresh_path().await;
                self.verify(&pending).await
            }
            HostRun::Exited { code, ref text } => {
                let why = failure_of(code);
                let details = format!("{}\n{}", describe(&run), clip(text, DETAILS_CHARS));
                if why == HelperFailure::DeclinedInInstaller && pending.job.scope == Scope::Everyone
                {
                    End::Declined(details)
                } else {
                    End::failed(why, details)
                }
            }
            HostRun::Failed(e) => End::failed(HelperFailure::Other, e),
        };
        let job = &mut pending.job;
        match end {
            End::Done(version) => {
                job.state = HelperJobState::Done;
                job.version = Some(version);
            }
            End::Failed(why, details) => {
                job.state = HelperJobState::Failed;
                job.failure = Some(why);
                job.details = Some(details);
            }
            End::Declined(details) => {
                job.state = HelperJobState::Cancelled;
                job.failure = Some(HelperFailure::DeclinedInInstaller);
                job.details = Some(details);
            }
            End::Cancelled(version) => {
                job.state = HelperJobState::Cancelled;
                job.version = version;
            }
        }
        job.finished_at = Some(Utc::now());
        let done = pending.job.clone();
        lock(&self.shared).change(&pending, |j| *j = done.clone());
        done
    }

    /// Returns once no installer of the package runs any more, or after a
    /// fixed time when none was ever seen.
    async fn installer_gone(&self, package: &str) {
        let start = tokio::time::Instant::now();
        let mut not_seen_since = None;
        loop {
            if self.host.installer_running(package) {
                not_seen_since = Some(0);
                // It hangs, or waits for an answer nobody gives.
                if start.elapsed() >= JOB_TIMEOUT {
                    tracing::warn!(package, "an installer still runs; no longer waiting for it");
                    return;
                }
            } else if let Some(looks) = &mut not_seen_since {
                *looks += 1;
                if *looks >= LOOKS_WITHOUT_INSTALLER {
                    return;
                }
            } else if start.elapsed() >= self.host.unseen_installer_wait() {
                return;
            }
            tokio::time::sleep(INSTALLER_POLL).await;
        }
    }

    /// The version that is there now, if it is another one than before.
    async fn changed_version(&self, pending: &PendingJob) -> Option<String> {
        self.host.refresh_path().await;
        let now = self.installed(pending.app).await?.version?;
        (pending.before.as_ref() != Some(&now)).then_some(now)
    }

    async fn verify(&self, pending: &PendingJob) -> End {
        let Some(found) = self.installed(pending.app).await else {
            return End::failed(
                HelperFailure::NotWorking,
                format!("{} was not found on PATH", pending.app.program),
            );
        };
        match found.version {
            None => End::failed(HelperFailure::NotWorking, found.problem.unwrap_or_default()),
            Some(v)
                if pending.job.action == HelperAction::Update
                    && pending.before.as_ref() == Some(&v) =>
            {
                End::failed(
                    HelperFailure::VersionUnchanged,
                    format!("{} still reports {v}", found.path.display()),
                )
            }
            Some(v) => End::Done(v),
        }
    }

    /// The name of the app that is being updated right now, if any. Work that
    /// may use it waits or is refused.
    pub fn updating(&self) -> Option<&'static str> {
        lock(&self.shared).updating
    }

    /// The latest job of one app since the app started.
    pub fn job(&self, id: &str) -> KitResult<Option<HelperJob>> {
        let app = known(id)?;
        Ok(lock(&self.shared).jobs.get(app.id).cloned())
    }

    /// Stop the running job. winget and what it started are ended, except an
    /// installer with administrator rights: the job then goes on until that is
    /// gone. Anything already installed stays.
    pub fn cancel(&self, job: uuid::Uuid) -> KitResult<()> {
        match &lock(&self.shared).running {
            Some((id, cancel)) if *id == job => {
                cancel.cancel();
                Ok(())
            }
            _ => Err(ProjectKitError::Conflict(
                "this install is no longer running".into(),
            )),
        }
    }

    /// Emergency stop.
    pub fn stop_all(&self) {
        if let Some((_, cancel)) = &lock(&self.shared).running {
            cancel.cancel();
        }
    }
}

enum End {
    Done(String),
    Failed(HelperFailure, String),
    /// The owner said no to Windows, or closed the installer.
    Declined(String),
    /// With the new version when the installer finished all the same.
    Cancelled(Option<String>),
}

impl End {
    fn failed(why: HelperFailure, details: String) -> Self {
        Self::Failed(why, details)
    }
}

fn describe(run: &HostRun) -> String {
    match run {
        HostRun::Exited { code: None, .. } => "it ended without an exit code".into(),
        HostRun::Exited { code: Some(c), .. } => {
            format!("it exited with {c} (0x{:08X})", c.cast_unsigned())
        }
        HostRun::TimedOut => "it did not finish in time and was stopped".into(),
        HostRun::Cancelled => "it was stopped".into(),
        HostRun::Failed(e) => e.clone(),
    }
}

fn read_published(run: HostRun) -> Result<String, String> {
    match run {
        HostRun::Exited {
            code: Some(0),
            text,
        } => published_version(&text)
            .ok_or_else(|| format!("winget's answer was not understood: {}", clip(&text, 200))),
        other => Err(format!("winget could not say: {}", describe(&other))),
    }
}

fn update_state(installed: Option<&InstalledApp>, published: Option<Published>) -> UpdateState {
    let (Some(have), Some(published)) = (installed, published) else {
        return UpdateState::Unknown { problem: None };
    };
    match (&have.version, published) {
        (_, Err(e)) => UpdateState::Unknown { problem: Some(e) },
        (None, _) => UpdateState::Unknown {
            problem: have.problem.clone(),
        },
        (Some(have), Ok(c)) if at_least(have, &c.version) => UpdateState::UpToDate {
            version: have.clone(),
            checked_at: c.at,
        },
        (Some(have), Ok(c)) => UpdateState::Available {
            from: have.clone(),
            to: c.version,
            checked_at: c.at,
        },
    }
}

/// winget's documented return codes (microsoft/winget-cli, returnCodes.md).
fn failure_of(code: Option<i32>) -> HelperFailure {
    match code.map(i32::cast_unsigned) {
        Some(0x8A15_0011) => HelperFailure::ChecksumMismatch,
        Some(0x8A15_0107) => HelperFailure::NoNetwork,
        Some(0x8A15_0101 | 0x8A15_0103 | 0x8A15_0111) => HelperFailure::InUse,
        Some(0x8A15_0102) => HelperFailure::AnotherInstall,
        // The second one is Windows' own "cancelled by the user" (1223).
        Some(0x8A15_010C | 0x8007_04C7) => HelperFailure::DeclinedInInstaller,
        Some(0x8A15_003A | 0x8A15_010F) => HelperFailure::BlockedByPolicy,
        Some(0x8A15_0109 | 0x8A15_010A) => HelperFailure::RestartNeeded,
        Some(0x8A15_002B) => HelperFailure::NoUpdateFound,
        _ => HelperFailure::Other,
    }
}
