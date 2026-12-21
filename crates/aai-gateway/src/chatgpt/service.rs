//! One sign-in attempt from the button to verified tokens, and the types the
//! screens read. Saving the result as an account is `gateway/chatgpt.rs`.

use super::crypto::{Attempt, new_host_id};
use super::id_token::{self, Identity};
use super::oauth::{OAuth, Returning, safe_code};
use super::store::{PlanRecord, PlanStore};
use super::tokens::{TokenSet, TokenSource, TokenVault};
use super::{ChatGptEndpoints, REGISTRATION_CLIENT_ID, SignInError};
use crate::gateway::GatewayError;
use crate::secrets::{SecretError, SecretStore};
use aai_core::id::AccountId;
use aai_oauth::{AnswerPage, LoopbackReturn, OAuthError};
use aai_storage::StorageError;
use chrono::{DateTime, Utc};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::oneshot;

/// OpenAI recommends at least ten minutes.
const SIGN_IN_TIMEOUT: Duration = Duration::from_secs(15 * 60);

/// This computer's host id. Kept in the credential store, not the database,
/// so a backup restored on another computer does not take it along.
const HOST_ID_REF: &str = "chatgpt:host-id";

/// OpenAI allows the port to vary between sign-ins, never the path.
const RETURN_PATH: &str = "/auth/callback";

/// What the browser tab says once it may be closed, in the user's language.
/// It must not say that the sign-in worked: that is not known yet.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct FinishPage {
    pub title: String,
    pub body: String,
}

impl From<OAuthError> for SignInError {
    fn from(e: OAuthError) -> Self {
        match e {
            OAuthError::TimedOut => Self::TimedOut,
            OAuthError::WrongIssuer => Self::BadIdentity("the answer came from someone else"),
            OAuthError::Refused { code, .. } if code == "access_denied" => Self::Declined,
            OAuthError::Refused { code, .. } => {
                Self::Refused(safe_code(&code).unwrap_or_else(|| "unknown error".into()))
            }
            other => Self::Listener(other.to_string()),
        }
    }
}

/// Whether the account can be used right now, as far as OpenAI has told us.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PlanState {
    Ready,
    /// Signed in, but the permission to use the plan was not given.
    PlanNotAllowed,
    SignedOut,
    /// OpenAI: this user, workspace or policy cannot use the plan here.
    NotEligible,
    /// OpenAI refuses the plan here for another reason, such as the country.
    RefusedHere,
    /// OpenAI: the plan's limit or the limit set for this app was reached.
    LimitReached,
    /// The last request failed for another reason; see the account's health.
    Problem,
}

#[derive(Debug, Clone, Serialize)]
pub struct PlanAccount {
    pub account_id: AccountId,
    pub email: Option<String>,
    /// The one ChatGPT account in use.
    pub active: bool,
    pub state: PlanState,
    pub background_use: bool,
    /// Show "You're using your ChatGPT plan" once, after the first sign-in.
    pub show_welcome: bool,
    pub connected_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct SignOutReport {
    /// False: OpenAI did not confirm it, so the user should also disconnect
    /// the app in ChatGPT's settings.
    pub confirmed_by_openai: bool,
}

/// A verified sign-in, not saved yet. Deliberately not `Debug`.
pub(crate) struct SignedIn {
    identity: Identity,
    client_id: String,
    scopes: Vec<String>,
    tokens: TokenSet,
    pub(crate) returning: Option<AccountId>,
}

impl SignedIn {
    pub(crate) fn record(&self, account_id: AccountId) -> PlanRecord {
        PlanRecord {
            account_id,
            client_id: self.client_id.clone(),
            subject: self.identity.subject.clone(),
            email: self.identity.email.clone(),
            scopes: self.scopes.clone(),
            background_use: false,
            welcome_seen: false,
            connected_at: aai_core::now(),
        }
    }
}

#[derive(Clone)]
pub(crate) struct ChatGptPlans {
    pub(crate) source: TokenSource,
    secrets: Arc<dyn SecretStore>,
    /// Cancels the attempt that is waiting for the browser. Closed when no
    /// attempt is waiting.
    waiting: Arc<Mutex<Option<oneshot::Sender<()>>>>,
}

/// An attempt whose listener is open. Open [`PreparedSignIn::url`] in the
/// user's browser, then hand this to `Gateway::finish_chatgpt_sign_in`.
/// Dropping it closes the listener and ends the attempt.
pub struct PreparedSignIn {
    url: String,
    redirect_uri: String,
    attempt: Attempt,
    listener: LoopbackReturn,
    cancelled: oneshot::Receiver<()>,
    returning: Option<PlanRecord>,
}

impl PreparedSignIn {
    /// Contains this attempt's one-time values: open it, do not log it.
    pub fn url(&self) -> &str {
        &self.url
    }
}

impl ChatGptPlans {
    pub fn new(
        pool: SqlitePool,
        secrets: Arc<dyn SecretStore>,
        client: reqwest::Client,
        endpoints: ChatGptEndpoints,
    ) -> Self {
        Self {
            source: TokenSource::new(
                TokenVault::new(secrets.clone()),
                PlanStore::new(pool),
                OAuth::new(client, endpoints),
            ),
            secrets,
            waiting: Arc::default(),
        }
    }

    fn host_id(&self) -> Result<String, SecretError> {
        if let Some(id) = self.secrets.get(HOST_ID_REF)? {
            return Ok(id);
        }
        let id = new_host_id().map_err(SecretError::Store)?;
        self.secrets.set(HOST_ID_REF, &id)?;
        Ok(id)
    }

    /// Open the listener and build the address for the browser. With
    /// `returning`, signs in again to that account.
    pub async fn prepare(
        &self,
        returning: Option<PlanRecord>,
    ) -> Result<PreparedSignIn, SignInError> {
        let (cancel, cancelled) = oneshot::channel();
        {
            let mut waiting = self.waiting.lock();
            if waiting.as_ref().is_some_and(|w| !w.is_closed()) {
                return Err(SignInError::AlreadyRunning);
            }
            *waiting = Some(cancel);
        }
        let host_id = self
            .host_id()
            .map_err(|e| SignInError::Listener(e.to_string()))?;
        let attempt = Attempt::new()?;
        let listener = LoopbackReturn::bind(RETURN_PATH, None).await?;
        let redirect_uri = listener.redirect_uri();
        let known = returning.as_ref().map(|r| Returning {
            client_id: r.client_id.clone(),
            email: r.email.clone(),
            // Only when the user is asking to allow what they declined before.
            ask_consent: !r.plan_allowed(),
        });
        let url =
            self.source
                .oauth
                .authorize_url(&attempt, &redirect_uri, &host_id, known.as_ref())?;
        Ok(PreparedSignIn {
            url,
            redirect_uri,
            attempt,
            listener,
            cancelled,
            returning,
        })
    }

    /// End the attempt that is waiting for the browser, if there is one.
    pub fn cancel(&self) -> bool {
        self.waiting
            .lock()
            .take()
            .is_some_and(|w| w.send(()).is_ok())
    }

    /// Wait for the browser, exchange the code and verify who signed in.
    pub async fn finish(
        &self,
        prepared: PreparedSignIn,
        page: &FinishPage,
    ) -> Result<SignedIn, SignInError> {
        let PreparedSignIn {
            redirect_uri,
            attempt,
            listener,
            cancelled,
            returning,
            ..
        } = prepared;
        let work = self.complete(listener, &attempt, &redirect_uri, returning.as_ref(), page);
        tokio::select! {
            biased;
            _ = cancelled => Err(SignInError::Cancelled),
            done = work => done,
        }
    }

    async fn complete(
        &self,
        listener: LoopbackReturn,
        attempt: &Attempt,
        redirect_uri: &str,
        returning: Option<&PlanRecord>,
        page: &FinishPage,
    ) -> Result<SignedIn, SignInError> {
        let oauth = &self.source.oauth;
        let issuer = &oauth.endpoints.issuer;
        let mut tab = AnswerPage::default();
        if !page.title.is_empty() {
            tab.title.clone_from(&page.title);
            tab.text.clone_from(&page.body);
        }
        let answer = listener.wait(&attempt.state, &tab, SIGN_IN_TIMEOUT).await?;
        let issued = answer.client_id().map(str::to_string);
        // Checks who answered first; OpenAI's discovery page promises `iss`.
        let code = answer.into_code(issuer, true)?;
        let client_id = match (returning, issued) {
            (Some(r), Some(id)) if id != r.client_id => return Err(SignInError::DifferentAccount),
            (Some(r), _) => r.client_id.clone(),
            (None, Some(id)) if id != REGISTRATION_CLIENT_ID => id,
            (None, _) => return Err(SignInError::RegistrationIncomplete),
        };
        let response = oauth
            .exchange(&client_id, &code, attempt.pkce.verifier(), redirect_uri)
            .await?;
        let scopes = response.scopes();
        let id_token = response
            .id_token
            .clone()
            .ok_or(SignInError::BadIdentity("no identity was sent"))?;
        let tokens = TokenSet::from_response(response, None)
            .ok_or(SignInError::BadAnswer("the renewal permission is missing"))?;
        let verified = async {
            let jwks = oauth.jwks().await?;
            let expected = id_token::Expected {
                issuer,
                client_id: &client_id,
                nonce: &attempt.nonce,
                now: aai_core::now().timestamp(),
            };
            let identity = id_token::verify(&id_token, &jwks, &expected)?;
            if returning.is_some_and(|r| r.subject != identity.subject) {
                return Err(SignInError::DifferentAccount);
            }
            Ok(identity)
        }
        .await;
        match verified {
            Ok(identity) => Ok(SignedIn {
                identity,
                client_id,
                scopes,
                tokens,
                returning: returning.map(|r| r.account_id),
            }),
            Err(e) => {
                // Tokens nobody will use must not stay valid.
                if !oauth.revoke(&client_id, &tokens.refresh_token).await {
                    tracing::warn!("a refused ChatGPT sign-in could not be revoked");
                }
                Err(e)
            }
        }
    }

    pub async fn record(&self, id: AccountId) -> Result<Option<PlanRecord>, StorageError> {
        self.source.store.get(id).await
    }

    /// Save tokens, then the record. The provider account must exist.
    pub async fn save(&self, id: AccountId, signed_in: &SignedIn) -> Result<(), GatewayError> {
        let _guard = self.source.lock(id).await;
        self.source.replace(id, &signed_in.tokens)?;
        self.source.store.save(&signed_in.record(id)).await?;
        Ok(())
    }

    /// Revoke at OpenAI, then forget the tokens here whatever the answer.
    pub async fn sign_out(&self, id: AccountId) -> Result<bool, GatewayError> {
        let _guard = self.source.lock(id).await;
        let record = self.source.store.get(id).await?;
        let confirmed = match (self.source.current(id), record) {
            (Ok(Some(t)), Some(r)) => {
                self.source
                    .oauth
                    .revoke(&r.client_id, &t.refresh_token)
                    .await
            }
            // Nothing is saved, so there is nothing left to revoke.
            (Ok(None), _) => true,
            (Ok(Some(_)), None) => false,
            (Err(e), _) => {
                tracing::warn!(error = %e, "the saved ChatGPT sign-in could not be read to revoke it");
                false
            }
        };
        self.source.forget(id)?;
        Ok(confirmed)
    }

    /// Give up a sign-in that could not be saved.
    pub async fn discard(&self, signed_in: &SignedIn) {
        self.source
            .oauth
            .revoke(&signed_in.client_id, &signed_in.tokens.refresh_token)
            .await;
    }

    pub async fn signed_in(&self, id: AccountId) -> Result<bool, SecretError> {
        let _guard = self.source.lock(id).await;
        Ok(self.source.current(id)?.is_some())
    }

    pub async fn set_background_use(&self, id: AccountId, on: bool) -> Result<bool, StorageError> {
        self.source.store.set_background_use(id, on).await
    }

    pub async fn set_welcome_seen(&self, id: AccountId) -> Result<bool, StorageError> {
        self.source.store.set_welcome_seen(id).await
    }
}
