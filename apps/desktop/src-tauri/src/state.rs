use crate::error::{ApiError, ApiResult};
use aai_app::AppCore;
use aai_core::CoreError;
use aai_security::{AuthMode, SecurityError, Session, SessionAuthority, SessionToken};
use std::path::PathBuf;

/// Everything commands need. Managed by Tauri; one per process.
pub struct AppState {
    pub core: AppCore,
    pub data_dir: PathBuf,
    pub log_dir: PathBuf,
    /// The signed-in human. Lives only here, in the command layer: nothing
    /// that runs for an AI employee can reach it.
    pub owner: OwnerSession,
}

/// Name of the single local owner created on first run.
const OWNER_DISPLAY_NAME: &str = "Owner";

/// The session of the person at this computer.
///
/// This build has one local owner and no app lock: the owner account is
/// created on first run without a password, and a session is opened at
/// startup. Human-only commands ask for [`OwnerSession::current`] and pass the
/// resulting actor to the core; they never pass a name or an id.
pub struct OwnerSession {
    /// `None` only if another part of the process took it first; then no
    /// human-only command can run.
    authority: Option<SessionAuthority>,
    token: tokio::sync::Mutex<Option<SessionToken>>,
}

impl OwnerSession {
    /// Take the session authority (possible once per process), create the
    /// owner on first run and open the session. Failures are logged and leave
    /// the application usable; human-only commands then fail with the reason.
    pub async fn start(core: &AppCore) -> Self {
        let Some(authority) = core.security.take_session_authority() else {
            tracing::error!("the session authority was already taken; approvals are unavailable");
            return Self {
                authority: None,
                token: tokio::sync::Mutex::new(None),
            };
        };
        let token = match Self::open(&authority).await {
            Ok(token) => Some(token),
            Err(e) => {
                tracing::error!(error = %e, "could not open the owner session; approvals are unavailable until this is resolved");
                None
            }
        };
        Self {
            authority: Some(authority),
            token: tokio::sync::Mutex::new(token),
        }
    }

    async fn open(authority: &SessionAuthority) -> Result<SessionToken, SecurityError> {
        if authority.needs_bootstrap().await? {
            authority.bootstrap_owner(OWNER_DISPLAY_NAME, None).await?;
            tracing::info!("created the local owner account (no app lock)");
        }
        let (_session, token) = authority.start_unlocked_session().await?;
        Ok(token)
    }

    /// The verified session behind this command. An expired session (idle
    /// timeout) is replaced by a new one while the app lock is off.
    pub async fn current(&self) -> ApiResult<Session> {
        let authority = self
            .authority
            .as_ref()
            .ok_or_else(|| denied("no signed-in session is available in this process"))?;
        let mut token = self.token.lock().await;
        if let Some(t) = token.as_ref() {
            match authority.authenticate(t).await {
                Ok(session) => return Ok(session),
                Err(SecurityError::SessionInvalid(_)) => {}
                Err(e) => return Err(CoreError::from(e).into()),
            }
        }
        if authority
            .service()
            .auth_mode()
            .await
            .map_err(CoreError::from)?
            == Some(AuthMode::Locked)
        {
            return Err(denied(
                "the app lock is on and this version has no sign-in screen yet",
            ));
        }
        let fresh = Self::open(authority).await.map_err(CoreError::from)?;
        let session = authority
            .authenticate(&fresh)
            .await
            .map_err(CoreError::from)?;
        *token = Some(fresh);
        Ok(session)
    }
}

fn denied(why: &str) -> ApiError {
    CoreError::PermissionDenied(why.to_string()).into()
}
