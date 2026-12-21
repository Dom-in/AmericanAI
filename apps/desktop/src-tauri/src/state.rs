use crate::error::{ApiError, ApiResult};
use aai_app::AppCore;
use aai_core::CoreError;
use aai_security::{
    AuthMode, CredentialKind, NewCredential, Role, Secret, SecurityError, Session,
    SessionAuthority, SessionToken, UserId,
};
use serde::Serialize;
use std::path::PathBuf;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use tauri::{Emitter, Manager};

/// Everything commands need. Managed by Tauri; one per process.
pub struct AppState {
    pub core: AppCore,
    pub data_dir: PathBuf,
    pub log_dir: PathBuf,
    /// The signed-in human. Lives only here, in the command layer: nothing
    /// that runs for an AI employee can reach it.
    pub owner: OwnerSession,
    /// The running automation engine; taken and shut down on exit (and
    /// before a restart that applies a restore).
    pub automation: tokio::sync::Mutex<Option<aai_app::automations::AutomationHandle>>,
    /// Import previews waiting to be adjusted and applied (`commands::bundle`).
    /// `ImportPlan` is deliberately not deserialisable: the webview refers to
    /// a plan by id and never sends one back.
    pub bundle_plans: tokio::sync::Mutex<BundlePlans>,
    /// Files picked for analysis on a task, until the person allows them
    /// (`commands::analysis`). The webview sees names, never paths.
    pub analysis_picks:
        tokio::sync::Mutex<std::collections::HashMap<aai_core::id::TaskId, Vec<PathBuf>>>,
    /// Discord Rich Presence (`commands::presence`). Cleared and closed on exit.
    pub presence: aai_presence::PresenceHandle,
    /// The audit trail check begun at this start.
    pub startup_audit: StartupAudit,
}

/// The check of the whole audit trail made at every start. It reads every
/// entry, so it runs beside the start; whoever asks for the result waits.
pub struct StartupAudit {
    core: AppCore,
    done: tokio::sync::watch::Receiver<bool>,
}

impl StartupAudit {
    pub fn spawn(core: AppCore) -> Self {
        let (tell, done) = tokio::sync::watch::channel(false);
        let checked = core.clone();
        tauri::async_runtime::spawn(async move {
            checked.verify_audit_trail().await;
            let _ = tell.send(true);
        });
        Self { core, done }
    }

    /// When a restore was just applied, check at once and wait for it; else
    /// `None`. Call it directly after the database is opened: the first entry
    /// written after a restore changes what the check finds.
    pub async fn after_restore(
        starts: &aai_app::recovery::starts::Starts,
        core: &AppCore,
    ) -> Option<Self> {
        if core.applied_restore().is_none()
            && starts.unaudited_restore().is_none()
            && starts.unaudited_undo().is_none()
        {
            return None;
        }
        core.verify_audit_trail_after_restore().await;
        crate::recovery::audit_restore(starts, core).await;
        let (_, done) = tokio::sync::watch::channel(true);
        Some(Self {
            core: core.clone(),
            done,
        })
    }

    /// Returns once the check has ended. If it died, returns too, and the
    /// result says that the trail could not be verified.
    pub async fn finished(&self) {
        if self.done.clone().wait_for(|done| *done).await.is_err() {
            tracing::error!("the audit trail check at startup did not finish");
            self.core.audit_check_died();
        }
    }
}

/// Import previews of this session, by id. At most [`BundlePlans::MAX`] are
/// kept; the oldest is dropped first.
#[derive(Default)]
pub struct BundlePlans {
    next: u64,
    plans: std::collections::BTreeMap<u64, aai_bundle::ImportPlan>,
}

impl BundlePlans {
    pub const MAX: usize = 8;

    pub fn insert(&mut self, plan: aai_bundle::ImportPlan) -> u64 {
        self.next += 1;
        self.plans.insert(self.next, plan);
        while self.plans.len() > Self::MAX {
            self.plans.pop_first();
        }
        self.next
    }

    pub fn get_mut(&mut self, id: u64) -> Option<&mut aai_bundle::ImportPlan> {
        self.plans.get_mut(&id)
    }

    pub fn take(&mut self, id: u64) -> Option<aai_bundle::ImportPlan> {
        self.plans.remove(&id)
    }
}

impl AppState {
    /// The core to read `what` from, once the signed-in person is allowed
    /// to (`AppCore::reading`). Every command that returns one company's
    /// content by id reads through this or takes the actor itself.
    pub async fn reading(&self, what: aai_app::Readable) -> ApiResult<&AppCore> {
        let actor = self.owner.current().await?.actor();
        Ok(self.core.reading(&actor, what).await?)
    }

    /// The core to make `change` with, once the signed-in person is allowed
    /// to (`AppCore::changing`). For the task, project and work commands,
    /// which do not take the actor themselves.
    pub async fn changing(&self, change: aai_app::Change) -> ApiResult<&AppCore> {
        let actor = self.owner.current().await?.actor();
        Ok(self.core.changing(&actor, change).await?)
    }

    /// The core, for reads that show no company's content: the model
    /// catalogue, the connected model pool, installed extensions, app
    /// status. Any signed-in person; refused while the app is locked.
    pub async fn signed_in(&self) -> ApiResult<&AppCore> {
        self.owner.current().await?;
        Ok(&self.core)
    }

    /// The core, once the signed-in person may take `action` on the app as a
    /// whole (settings, accounts, backups, the audit trail): owner and admin
    /// by the role matrix. A refusal is audited by the security service.
    pub async fn app_action(&self, action: aai_security::Action) -> ApiResult<&AppCore> {
        let actor = self.owner.current().await?.actor();
        self.core
            .security
            .require(&actor, action, &aai_security::Resource::App)
            .await?;
        Ok(&self.core)
    }

    /// Stop the automation engine and wait for it. Runs in flight are
    /// persisted step by step and settled at the next start.
    pub async fn stop_automation(&self) {
        let Some(handle) = self.automation.lock().await.take() else {
            return;
        };
        match handle.shutdown().await {
            Ok(()) => tracing::info!("automation engine stopped"),
            Err(e) => tracing::error!(error = %e, "the automation engine did not stop cleanly"),
        }
    }
}

/// Name of the single local owner created on first run.
const OWNER_DISPLAY_NAME: &str = "Owner";
/// Webview event: the app has just locked (lock now, idle or session expiry).
pub const SESSION_LOCKED_EVENT: &str = "aai://session-locked";

/// The session of the person at this computer.
///
/// Without an app lock (`AuthMode::Unlocked`) the owner account has no
/// password and a session is opened at startup and renewed when it expires.
/// With the app lock on (`AuthMode::Locked`) nobody is signed in until the
/// passphrase is entered on the lock screen; while locked, the command gate
/// (`gate.rs`) refuses everything but signing in, the emergency stop and the
/// appearance settings. Human-only commands ask for [`OwnerSession::current`]
/// and pass the resulting actor to the core; they never pass a name or an id.
pub struct OwnerSession {
    /// `None` only if another part of the process took it first; then no
    /// human-only command can run.
    authority: Option<SessionAuthority>,
    token: tokio::sync::Mutex<Option<SessionToken>>,
    /// True while the app lock is on and nobody is signed in. Read without
    /// awaiting by the command gate.
    locked: AtomicBool,
    /// With the app lock on: when the signed-in session ends if it is not
    /// used again (Unix milliseconds), as the security service last said.
    /// `i64::MAX` without an app lock (an expired session is renewed). The
    /// gate reads it without awaiting, so a command that never asks for the
    /// session still cannot run once the session has expired.
    lock_deadline_ms: AtomicI64,
    /// For telling the webview that the app locked.
    app: OnceLock<tauri::AppHandle>,
}

/// How often the idle watch checks the lock deadline.
const IDLE_WATCH_INTERVAL: std::time::Duration = std::time::Duration::from_secs(10);

/// What the lock screen and Settings need to know.
#[derive(Debug, Clone, Serialize)]
pub struct SessionState {
    /// `None` before the owner exists (not expected after startup).
    pub mode: Option<AuthMode>,
    pub locked: bool,
    /// Who is signed in.
    pub user: Option<SignedInUser>,
    /// Who can sign in on the lock screen (only while nobody is signed in).
    pub candidates: Vec<LockCandidate>,
    /// A session unused for this long ends; with the app lock on, the app locks.
    pub idle_timeout_secs: u64,
    /// False when this process could not take the session authority.
    pub available: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct SignedInUser {
    pub id: UserId,
    pub display_name: String,
    pub role: Role,
}

#[derive(Debug, Clone, Serialize)]
pub struct LockCandidate {
    pub id: UserId,
    pub display_name: String,
    pub credential: CredentialKind,
}

/// A recovery code, shown to the owner once. Nothing keeps a copy.
#[derive(Debug, Clone, Serialize)]
pub struct RecoveryCode {
    pub recovery_code: String,
}

impl OwnerSession {
    /// Take the session authority (possible once per process), create the
    /// owner on first run and, without an app lock, open the session. With
    /// the app lock on, the app starts locked. Failures are logged and leave
    /// the application usable; human-only commands then fail with the reason.
    pub async fn start(core: &AppCore) -> Self {
        let Some(authority) = core.security.take_session_authority() else {
            tracing::error!("the session authority was already taken; approvals are unavailable");
            return Self::with(None, None, false);
        };
        match authority.service().auth_mode().await {
            Ok(Some(AuthMode::Locked)) => {
                tracing::info!("the app lock is on; starting locked");
                return Self::with(Some(authority), None, true);
            }
            Ok(_) => {}
            Err(e) => {
                tracing::error!(error = %e, "could not read the app lock setting; starting locked");
                return Self::with(Some(authority), None, true);
            }
        }
        let token = match Self::open_unlocked(&authority).await {
            Ok(token) => Some(token),
            Err(e) => {
                tracing::error!(error = %e, "could not open the owner session; approvals are unavailable until this is resolved");
                None
            }
        };
        Self::with(Some(authority), token, false)
    }

    fn with(
        authority: Option<SessionAuthority>,
        token: Option<SessionToken>,
        locked: bool,
    ) -> Self {
        Self {
            authority,
            token: tokio::sync::Mutex::new(token),
            locked: AtomicBool::new(locked),
            lock_deadline_ms: AtomicI64::new(i64::MAX),
            app: OnceLock::new(),
        }
    }

    /// Where lock events go. Called once during setup.
    pub fn attach(&self, app: tauri::AppHandle) {
        if self.app.set(app.clone()).is_err() {
            tracing::warn!("the session was already attached to the app");
            return;
        }
        Self::spawn_idle_watch(app);
    }

    /// Whether the app is locked now: locked explicitly, or the app lock is
    /// on and the session has passed its idle or absolute limit (which
    /// locks the app and tells the window).
    pub fn is_locked(&self) -> bool {
        self.is_locked_at(chrono::Utc::now())
    }

    pub(crate) fn is_locked_at(&self, now: chrono::DateTime<chrono::Utc>) -> bool {
        if self.locked.load(Ordering::SeqCst) {
            return true;
        }
        if now.timestamp_millis() >= self.lock_deadline_ms.load(Ordering::SeqCst) {
            tracing::info!("the owner session expired; locking");
            self.set_locked(true);
            return true;
        }
        false
    }

    /// The command gate: whether `command` may run now. Every command but
    /// the lock screen's is refused while locked, including after the
    /// session expired without any command asking for it.
    pub fn admits(&self, command: &str) -> bool {
        self.admits_at(command, chrono::Utc::now())
    }

    pub(crate) fn admits_at(&self, command: &str, now: chrono::DateTime<chrono::Utc>) -> bool {
        crate::gate::allowed_while_locked(command) || !self.is_locked_at(now)
    }

    /// Lock the app once the session expires, even when no command runs, so
    /// the lock screen shows. Started once, by [`OwnerSession::attach`].
    fn spawn_idle_watch(app: tauri::AppHandle) {
        use tauri::Manager;
        let spawned = std::thread::Builder::new()
            .name("idle-watch".into())
            .spawn(move || {
                loop {
                    std::thread::sleep(IDLE_WATCH_INTERVAL);
                    if let Some(state) = app.try_state::<AppState>() {
                        state.owner.is_locked();
                    }
                }
            });
        if let Err(e) = spawned {
            tracing::error!(error = %e, "could not start the idle watch; the app locks at the next command instead");
        }
    }

    /// Remember when `session` ends. Only a passphrase session locks the
    /// app when it ends; without an app lock an expired session is renewed.
    fn note_session(&self, session: &Session) {
        let deadline = match session.auth() {
            aai_security::AuthStrength::Password => session.expires_at().timestamp_millis(),
            aai_security::AuthStrength::Unlocked => i64::MAX,
            // Never the desk session; listed so the match stays complete.
            aai_security::AuthStrength::PairedChannel | aai_security::AuthStrength::PairedChat => {
                session.expires_at().timestamp_millis()
            }
        };
        self.lock_deadline_ms.store(deadline, Ordering::SeqCst);
    }

    fn set_locked(&self, locked: bool) {
        let was = self.locked.swap(locked, Ordering::SeqCst);
        if locked && !was {
            tracing::info!("the app is locked");
            // Nobody signed in: nothing listens or speaks.
            if let Some(app) = self.app.get()
                && let Some(state) = tauri::Manager::try_state::<AppState>(app)
            {
                state.core.voice.cancel(None);
                state.core.voice.hush(None);
            }
            if let Some(app) = self.app.get()
                && let Err(e) = app.emit(SESSION_LOCKED_EVENT, ())
            {
                tracing::error!(error = %e, "could not tell the window that the app locked");
            }
            // Discord shows nothing but "locked" at once, without waiting for the feed.
            if let Some(state) = self.app.get().and_then(|a| a.try_state::<AppState>()) {
                state.presence.update_state(|s| {
                    s.locked = true;
                    s.company = None;
                    s.repository = None;
                    s.focus = None;
                });
            }
        }
    }

    async fn open_unlocked(authority: &SessionAuthority) -> Result<SessionToken, SecurityError> {
        if authority.needs_bootstrap().await? {
            authority.bootstrap_owner(OWNER_DISPLAY_NAME, None).await?;
            tracing::info!("created the local owner account (no app lock)");
        }
        let (_session, token) = authority.start_unlocked_session().await?;
        Ok(token)
    }

    fn authority(&self) -> ApiResult<&SessionAuthority> {
        self.authority
            .as_ref()
            .ok_or_else(|| denied("no signed-in session is available in this process"))
    }

    async fn mode(&self) -> ApiResult<Option<AuthMode>> {
        Ok(self
            .authority()?
            .service()
            .auth_mode()
            .await
            .map_err(CoreError::from)?)
    }

    /// The verified session behind this command. Without an app lock an
    /// expired session (idle timeout) is replaced by a new one; with the app
    /// lock on, an expired session locks the app.
    pub async fn current(&self) -> ApiResult<Session> {
        let authority = self.authority()?;
        let mut token = self.token.lock().await;
        if let Some(t) = token.as_ref() {
            match authority.authenticate(t).await {
                Ok(session) => {
                    self.note_session(&session);
                    return Ok(session);
                }
                Err(SecurityError::SessionInvalid(why)) => {
                    tracing::info!(%why, "the owner session ended");
                    *token = None;
                }
                Err(e) => return Err(CoreError::from(e).into()),
            }
        }
        if self.mode().await? == Some(AuthMode::Locked) {
            self.set_locked(true);
            return Err(locked_error());
        }
        let fresh = Self::open_unlocked(authority)
            .await
            .map_err(CoreError::from)?;
        let session = authority
            .authenticate(&fresh)
            .await
            .map_err(CoreError::from)?;
        *token = Some(fresh);
        self.note_session(&session);
        self.set_locked(false);
        Ok(session)
    }

    pub async fn state(&self) -> ApiResult<SessionState> {
        let Some(authority) = self.authority.as_ref() else {
            return Ok(SessionState {
                mode: None,
                locked: false,
                user: None,
                candidates: Vec::new(),
                idle_timeout_secs: 0,
                available: false,
            });
        };
        let mode = self.mode().await?;
        let policy = authority
            .service()
            .policy()
            .await
            .map_err(CoreError::from)?;
        let user = match self.current().await {
            Ok(s) => Some(SignedInUser {
                id: s.user_id(),
                display_name: s.display_name().to_string(),
                role: s.role(),
            }),
            Err(_) if self.is_locked() => None,
            Err(e) => return Err(e),
        };
        let candidates = if user.is_none() {
            authority
                .login_candidates()
                .await
                .map_err(CoreError::from)?
                .into_iter()
                .map(|c| LockCandidate {
                    id: c.id,
                    display_name: c.display_name,
                    credential: c.credential,
                })
                .collect()
        } else {
            Vec::new()
        };
        Ok(SessionState {
            mode,
            locked: self.is_locked(),
            user,
            candidates,
            idle_timeout_secs: policy.session.idle_timeout_secs,
            available: true,
        })
    }

    /// Lock now: the session ends and the lock screen shows. Needs the app lock to be on.
    pub async fn lock(&self) -> ApiResult<()> {
        let authority = self.authority()?;
        if self.mode().await? != Some(AuthMode::Locked) {
            return Err(CoreError::Invalid(
                "set a passphrase in Settings first; without one there is nothing to unlock with"
                    .into(),
            )
            .into());
        }
        let mut token = self.token.lock().await;
        if let Some(t) = token.take() {
            authority.logout(&t).await.map_err(CoreError::from)?;
        }
        self.set_locked(true);
        Ok(())
    }

    /// Sign in on the lock screen. `user` may be omitted when only one person can sign in.
    pub async fn unlock(&self, user: Option<UserId>, passphrase: String) -> ApiResult<()> {
        let authority = self.authority()?;
        let user = match user {
            Some(u) => u,
            None => single_candidate(authority).await?,
        };
        let (session, fresh) = authority
            .login(user, &Secret::new(passphrase))
            .await
            .map_err(CoreError::from)?;
        *self.token.lock().await = Some(fresh);
        self.note_session(&session);
        self.set_locked(false);
        Ok(())
    }

    /// Forgotten passphrase: set a new one with the recovery code, then sign in with it.
    pub async fn recover(
        &self,
        user: Option<UserId>,
        recovery_code: String,
        new_passphrase: String,
    ) -> ApiResult<RecoveryCode> {
        let authority = self.authority()?;
        let user = match user {
            Some(u) => u,
            None => single_candidate(authority).await?,
        };
        let next = authority
            .recover_with_code(
                user,
                &recovery_code,
                NewCredential::password(new_passphrase.clone()),
            )
            .await
            .map_err(CoreError::from)?;
        let (session, fresh) = authority
            .login(user, &Secret::new(new_passphrase))
            .await
            .map_err(CoreError::from)?;
        *self.token.lock().await = Some(fresh);
        self.note_session(&session);
        self.set_locked(false);
        Ok(RecoveryCode {
            recovery_code: next.expose().clone(),
        })
    }

    /// Turn the app lock on with a passphrase. Every session ends; the owner
    /// stays signed in with a new session opened with that passphrase.
    pub async fn enable_lock(&self, passphrase: String) -> ApiResult<RecoveryCode> {
        let authority = self.authority()?;
        let session = self.current().await?;
        let code = authority
            .service()
            .enable_app_lock(&session, NewCredential::password(passphrase.clone()))
            .await
            .map_err(CoreError::from)?;
        let (signed_in, fresh) = authority
            .login(session.user_id(), &Secret::new(passphrase))
            .await
            .map_err(CoreError::from)?;
        *self.token.lock().await = Some(fresh);
        self.note_session(&signed_in);
        self.set_locked(false);
        Ok(RecoveryCode {
            recovery_code: code.expose().clone(),
        })
    }

    /// Turn the app lock off. The passphrase is asked again; passwords and
    /// the recovery code are deleted and a session without a lock is opened.
    pub async fn disable_lock(&self, passphrase: String) -> ApiResult<()> {
        let authority = self.authority()?;
        self.current().await?;
        let mut token = self.token.lock().await;
        let t = token.as_ref().ok_or_else(locked_error)?;
        let session = authority
            .reauthenticate(t, &Secret::new(passphrase))
            .await
            .map_err(CoreError::from)?;
        authority
            .service()
            .disable_app_lock(&session)
            .await
            .map_err(CoreError::from)?;
        *token = Some(
            Self::open_unlocked(authority)
                .await
                .map_err(CoreError::from)?,
        );
        self.lock_deadline_ms.store(i64::MAX, Ordering::SeqCst);
        self.set_locked(false);
        Ok(())
    }

    /// The owner deciding from the paired phone (aai-ownerlink): a short-lived
    /// session that may decide held actions below Critical and nothing else.
    pub async fn owner_channel_actor(
        &self,
        channel: &str,
        sender_hash: &str,
    ) -> ApiResult<aai_security::Actor> {
        Ok(self
            .authority()?
            .owner_channel_actor(channel, sender_hash)
            .await
            .map_err(CoreError::from)?)
    }

    /// The owner writing from a paired Discord account: a short-lived session
    /// that may read tasks, write to employees, create tasks and pause work.
    pub async fn owner_chat_actor(
        &self,
        chat: &str,
        sender_hash: &str,
    ) -> ApiResult<aai_security::Actor> {
        Ok(self
            .authority()?
            .owner_chat_actor(chat, sender_hash)
            .await
            .map_err(CoreError::from)?)
    }

    /// End the session made by [`Self::owner_channel_actor`] or
    /// [`Self::owner_chat_actor`].
    pub async fn end_owner_channel_actor(&self, actor: &aai_security::Actor) -> ApiResult<()> {
        Ok(self
            .authority()?
            .end_owner_channel_actor(actor)
            .await
            .map_err(CoreError::from)?)
    }

    /// Enter the passphrase again before an action that asks for it (restoring a backup).
    pub async fn reauthenticate(&self, passphrase: String) -> ApiResult<()> {
        let authority = self.authority()?;
        self.current().await?;
        let token = self.token.lock().await;
        let t = token.as_ref().ok_or_else(locked_error)?;
        let session = authority
            .reauthenticate(t, &Secret::new(passphrase))
            .await
            .map_err(CoreError::from)?;
        self.note_session(&session);
        Ok(())
    }
}

async fn single_candidate(authority: &SessionAuthority) -> ApiResult<UserId> {
    let candidates = authority
        .login_candidates()
        .await
        .map_err(CoreError::from)?;
    match candidates.as_slice() {
        [only] => Ok(only.id),
        [] => Err(CoreError::Invalid("nobody can sign in with a passphrase".into()).into()),
        _ => Err(CoreError::Invalid("choose who is signing in".into()).into()),
    }
}

/// What every refused command says while the app is locked.
pub fn locked_error() -> ApiError {
    denied("AmericanAI is locked; enter your passphrase to continue")
}

fn denied(why: &str) -> ApiError {
    CoreError::PermissionDenied(why.to_string()).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    const PASS: &str = "correct horse battery";

    #[tokio::test(flavor = "multi_thread")]
    async fn the_audit_result_waits_for_the_check_started_with_the_app() {
        let core = AppCore::open_in_memory().await.unwrap();
        let check = StartupAudit::spawn(core.clone());
        check.finished().await;
        assert!(core.audit_integrity().is_some());
        check.finished().await; // asking again returns at once
    }

    #[tokio::test]
    async fn a_check_that_died_does_not_hold_up_the_window_and_is_shown() {
        let core = AppCore::open_in_memory().await.unwrap();
        let (tell, done) = tokio::sync::watch::channel(false);
        let check = StartupAudit {
            core: core.clone(),
            done,
        };
        let waits = tokio::time::timeout(std::time::Duration::from_millis(50), check.finished());
        assert!(waits.await.is_err(), "still checking");
        drop(tell);
        check.finished().await;
        let shown = core.audit_integrity().unwrap();
        assert!(shown.problems[0].contains("could not be verified"));
    }

    /// The order of `setup()` after a restore, with the app lock off.
    #[tokio::test]
    async fn a_restore_is_explained_and_leaves_no_tampering_alert() {
        use aai_gateway::{MemorySecretStore, SecretStore};
        let dir = std::env::temp_dir().join(format!("aai-restored-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let secrets: std::sync::Arc<dyn SecretStore> =
            std::sync::Arc::new(MemorySecretStore::default());

        let core = AppCore::open_with_secrets(&dir, secrets.clone())
            .await
            .unwrap();
        let owner = OwnerSession::start(&core).await;
        let actor = owner.current().await.unwrap().actor();
        let backup = core.backup_create(&actor, None).await.unwrap();
        let plan = core.restore_plan(&backup.path, None).await.unwrap();
        core.restore_stage(&actor, &plan.confirmation_token, None, false)
            .await
            .unwrap();
        core.db.close().await;
        drop((owner, core));

        for restored in [true, false] {
            let starts = aai_app::recovery::starts::Starts::begin(&dir, false);
            let core = AppCore::open_with_secrets(&dir, secrets.clone())
                .await
                .unwrap();
            let check = StartupAudit::after_restore(&starts, &core).await;
            assert_eq!(check.is_some(), restored);
            let owner = OwnerSession::start(&core).await;
            assert!(owner.current().await.is_ok());
            if let Some(check) = check {
                check.finished().await;
                let shown = core.audit_integrity().unwrap();
                assert!(
                    shown
                        .problems
                        .iter()
                        .any(|p| p.contains("was restored at this start")),
                    "{shown:?}"
                );
            }
            let later = core.verify_audit_trail().await;
            assert!(later.problems.is_empty(), "{later:?}");
            assert_eq!(later.report.unwrap().tamper_alerts, 0);
            core.db.close().await;
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn the_app_lock_locks_unlocks_and_recovers() {
        let core = AppCore::open_in_memory().await.unwrap();
        let owner = OwnerSession::start(&core).await;
        let state = owner.state().await.unwrap();
        assert_eq!(state.mode, Some(AuthMode::Unlocked));
        assert!(!state.locked && state.user.is_some());
        let refused = owner.lock().await;
        assert!(refused.is_err(), "no passphrase, nothing to unlock with");

        let code = owner.enable_lock(PASS.into()).await.unwrap();
        assert!(!code.recovery_code.is_empty());
        assert!(!owner.is_locked(), "the owner stays signed in");
        assert!(owner.current().await.is_ok());

        owner.lock().await.unwrap();
        assert!(owner.is_locked());
        assert_eq!(owner.current().await.unwrap_err().code, "permission_denied");
        let state = owner.state().await.unwrap();
        assert!(state.locked && state.user.is_none());
        assert_eq!(state.candidates.len(), 1);

        assert!(owner.unlock(None, "wrong passphrase".into()).await.is_err());
        assert!(owner.is_locked());
        owner.unlock(None, PASS.into()).await.unwrap();
        assert!(!owner.is_locked());
        assert!(owner.current().await.is_ok());

        // Forgotten passphrase.
        owner.lock().await.unwrap();
        let next = owner
            .recover(
                None,
                code.recovery_code.clone(),
                "a brand new passphrase".into(),
            )
            .await
            .unwrap();
        assert_ne!(next.recovery_code, code.recovery_code);
        assert!(!owner.is_locked());

        // Turning it off asks for the passphrase.
        assert!(owner.disable_lock(PASS.into()).await.is_err());
        owner
            .disable_lock("a brand new passphrase".into())
            .await
            .unwrap();
        let state = owner.state().await.unwrap();
        assert_eq!(state.mode, Some(AuthMode::Unlocked));
        assert!(state.user.is_some());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn after_the_idle_timeout_the_gate_refuses_commands_that_never_ask_for_the_session() {
        let core = AppCore::open_in_memory().await.unwrap();
        let owner = OwnerSession::start(&core).await;
        // Without an app lock an expired session is renewed: nothing locks.
        let far = chrono::Utc::now() + chrono::Duration::days(365);
        assert!(owner.admits_at("org_view", far));

        owner.enable_lock(PASS.into()).await.unwrap();
        let ends = owner.current().await.unwrap().expires_at();
        let before = ends - chrono::Duration::seconds(1);
        assert!(owner.admits_at("org_view", before));
        assert!(!owner.is_locked());

        // Idle past the limit; no command has called `current()` since.
        let after = ends + chrono::Duration::seconds(1);
        assert!(
            !owner.admits_at("org_view", after),
            "a protected command is refused"
        );
        assert!(!owner.admits_at("company_update", after));
        assert!(owner.is_locked(), "and the app is now locked");
        assert!(
            owner.admits("session_unlock"),
            "the lock screen still works"
        );
        assert!(owner.admits("emergency_stop_set"));
        assert!(!owner.admits("org_view"));

        owner.unlock(None, PASS.into()).await.unwrap();
        assert!(owner.admits("org_view"));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_locked_installation_starts_locked() {
        let core = AppCore::open_in_memory().await.unwrap();
        let first = OwnerSession::start(&core).await;
        first.enable_lock(PASS.into()).await.unwrap();
        // A restart: a new process takes the authority of a fresh service over the same database.
        let again = AppCore::assemble(
            core.db.clone(),
            std::sync::Arc::new(aai_gateway::MemorySecretStore::default()),
            std::env::temp_dir(),
        )
        .await
        .unwrap();
        let owner = OwnerSession::start(&again).await;
        assert!(owner.is_locked());
        assert!(owner.current().await.is_err());
    }
}
