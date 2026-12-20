//! Signing in and out, as the owner does it.

use super::client::{Client, NotGranted, sign_in_page};
use super::discovery::{Discovered, discover};
use super::net::Net;
use super::{SignInStatus, SignIns};
use crate::config::{HttpAuth, HttpConfig, McpServer, McpServerId, McpServerPatch, McpTransport};
use crate::error::{McpError, McpResult};
use crate::manager::McpManager;
use crate::store::SignInRecord;
use aai_gateway::SecretStore;
use aai_oauth::{AnswerPage, LoopbackReturn, OAuthError, Pkce, State};
use reqwest::Url;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::fmt;
use std::sync::Arc;
use std::time::Duration;
use tokio_util::sync::CancellationToken;

const RETURN_PATH: &str = "/callback";
/// For apps the owner registers by hand: the address must be known before.
const OWN_CLIENT_PORT: u16 = 47_621;
/// How long the owner may take in the browser.
const PATIENCE: Duration = Duration::from_secs(600);
/// Signing out waits no longer than this for the service.
const REVOKE_TIMEOUT: Duration = Duration::from_secs(15);

/// What a sign-in would do, to show before the browser opens.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SignInPlan {
    /// The sign-in service, as the server named it and as it names itself.
    pub issuer: String,
    /// The host, and the port if it is unusual, of the page the browser will
    /// open. The service may keep it somewhere else than its own address.
    pub page_host: String,
    /// Rights that will be asked for, in the service's own words: untrusted.
    pub scopes: Vec<String>,
    /// The service does not let apps introduce themselves: the owner has to
    /// register one there and enter its id.
    pub needs_own_client: bool,
    /// The return address to enter there.
    pub own_client_redirect_uri: String,
}

/// An app the owner registered with the sign-in service.
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OwnClient {
    pub id: String,
    #[serde(default)]
    pub secret: Option<String>,
}

impl fmt::Debug for OwnClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OwnClient")
            .field("id", &self.id)
            .field("has_secret", &self.secret.is_some())
            .finish()
    }
}

/// The owner's decision to sign in.
#[derive(Debug, Clone)]
pub struct SignInRequest {
    /// The service the owner was shown ([`SignInPlan::issuer`]).
    pub issuer: String,
    /// The page the owner was shown ([`SignInPlan::page_host`]).
    pub page_host: String,
    pub own_client: Option<OwnClient>,
    /// What the browser shows at the end.
    pub page: AnswerPage,
    pub by: String,
}

/// Whether the service was told that the tokens are no longer wanted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TokenRevocation {
    Revoked,
    /// The service has no way to do it. Tokens run out by themselves.
    NotOffered,
    /// It did not confirm. The tokens may work until they run out.
    Failed,
    /// There was no token left to withdraw.
    NothingToRevoke,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SignOutReport {
    pub issuer: String,
    pub revocation: TokenRevocation,
}

fn http(server: &McpServer) -> McpResult<(&HttpConfig, Url)> {
    let McpTransport::Http(config) = &server.transport else {
        return Err(McpError::Invalid(
            "only remote servers have a browser sign-in".into(),
        ));
    };
    let typed_in = matches!(config.auth, HttpAuth::Bearer { .. })
        || config
            .headers
            .keys()
            .any(|h| h.eq_ignore_ascii_case("authorization"));
    if typed_in {
        return Err(McpError::Invalid(
            "this server uses a token you entered; remove it and add it again to sign in with the browser".into(),
        ));
    }
    let url = Url::parse(&config.url).map_err(|e| McpError::Invalid(format!("server URL: {e}")))?;
    Ok((config, url))
}

/// A URL's host, with the port unless it is the usual one.
fn host_of(url: &Url) -> String {
    let host = url.host_str().unwrap_or_default();
    match url.port() {
        Some(port) => format!("{host}:{port}"),
        None => host.to_string(),
    }
}

fn flow_error(e: OAuthError) -> McpError {
    match e {
        OAuthError::Refused { code, description } => McpError::SignIn(format!(
            "the sign-in service refused: {}",
            crate::sanitize::sanitize_line(
                &description.map_or(code.clone(), |d| format!("{code}: {d}")),
                300
            )
        )),
        e => McpError::SignIn(e.to_string()),
    }
}

/// Removes the waiting entry however the sign-in ends.
struct Waiting<'a> {
    sign_ins: &'a SignIns,
    id: McpServerId,
    cancel: CancellationToken,
}

impl<'a> Waiting<'a> {
    fn begin(sign_ins: &'a SignIns, id: McpServerId) -> McpResult<Self> {
        let cancel = CancellationToken::new();
        let mut waiting = sign_ins.waiting.lock();
        if waiting.contains_key(&id) {
            return Err(McpError::Conflict(
                "a sign-in for this server is already waiting in the browser".into(),
            ));
        }
        waiting.insert(id, cancel.clone());
        Ok(Self {
            sign_ins,
            id,
            cancel,
        })
    }
}

impl Drop for Waiting<'_> {
    fn drop(&mut self) {
        self.sign_ins.waiting.lock().remove(&self.id);
    }
}

impl McpManager {
    /// Give the manager a place for tokens. Without it, browser sign-in is
    /// refused. A second call changes nothing.
    pub fn with_token_store(self, vault: Arc<dyn SecretStore>) -> Self {
        let inner = &self.inner;
        inner.sign_ins.get_or_init(|| {
            Arc::new(SignIns::new(
                inner.store.clone(),
                inner.bus.clone(),
                vault,
                inner.config.connect_timeout,
            ))
        });
        self
    }

    fn sign_ins(&self) -> McpResult<&Arc<SignIns>> {
        self.inner
            .sign_ins
            .get()
            .ok_or_else(|| McpError::Invalid("there is no place to keep a sign-in".into()))
    }

    /// Where a server's sign-in stands; `None` when there is none.
    pub async fn sign_in_status(&self, id: McpServerId) -> McpResult<Option<SignInStatus>> {
        match self.inner.sign_ins.get() {
            Some(sign_ins) => sign_ins.status(id).await,
            None => Ok(None),
        }
    }

    async fn discover(&self, server: &Url) -> McpResult<(Net, Discovered)> {
        let net = Net::for_server(server, self.inner.config.connect_timeout).await?;
        let found = discover(&net, server).await?;
        Ok((net, found))
    }

    /// Ask the server how to sign in. Nothing is sent but the questions.
    pub async fn sign_in_plan(&self, id: McpServerId) -> McpResult<SignInPlan> {
        let server = self.get_server(id).await?;
        let (_, url) = http(&server)?;
        let (_, found) = self.discover(&url).await?;
        Ok(SignInPlan {
            scopes: self.scopes_to_ask(id, &found).await?,
            needs_own_client: found.service.registration_endpoint.is_none(),
            own_client_redirect_uri: format!("http://127.0.0.1:{OWN_CLIENT_PORT}{RETURN_PATH}"),
            page_host: host_of(&found.service.authorization_endpoint),
            issuer: found.service.issuer,
        })
    }

    /// What the server names now, what was given before and what it asked for
    /// since, so a new sign-in never takes access away.
    async fn scopes_to_ask(&self, id: McpServerId, found: &Discovered) -> McpResult<Vec<String>> {
        let mut scopes = found.scopes.clone();
        let before = self.inner.store.sign_in(id).await?;
        if let Some(r) = before.filter(|r| r.issuer == found.service.issuer) {
            for s in r.scopes.into_iter().chain(r.missing_scopes) {
                if !scopes.contains(&s) {
                    scopes.push(s);
                }
            }
        }
        Ok(scopes)
    }

    /// Sign in: open the page, wait for the owner, keep the tokens. Returns
    /// when the owner is done, cancels ([`Self::cancel_sign_in`]) or takes
    /// too long. An earlier sign-in stays in use until the new one worked.
    pub async fn sign_in(
        &self,
        id: McpServerId,
        request: SignInRequest,
        open: &(dyn Fn(&str) -> Result<(), OAuthError> + Send + Sync),
    ) -> McpResult<SignInStatus> {
        let sign_ins = self.sign_ins()?;
        let server = self.get_server(id).await?;
        let (config, url) = http(&server)?;
        let waiting = Waiting::begin(sign_ins, id)?;
        let attempt = self.in_browser(id, &url, &request, open);
        let (net, found, client, granted, scopes) = tokio::select! {
            done = attempt => done?,
            () = waiting.cancel.cancelled() => return Err(McpError::Cancelled),
        };

        let mut record = SignInRecord {
            server_url: config.url.clone(),
            issuer: found.service.issuer.clone(),
            resource: found.resource.clone(),
            client_id: client.id.clone(),
            client_auth: client.auth,
            token_endpoint: found.service.token_endpoint.to_string(),
            revocation_endpoint: found
                .service
                .revocation_endpoint
                .as_ref()
                .map(Url::to_string),
            scopes,
            missing_scopes: Vec::new(),
            expires_at: None,
            ended: false,
            signed_in_by: request.by,
            signed_in_at: aai_core::now(),
        };
        let earlier;
        {
            let lock = sign_ins.lock(id);
            let _held = lock.lock().await;
            earlier = match self.inner.store.sign_in(id).await? {
                Some(record) => sign_ins.read_secrets(id).ok().flatten().zip(Some(record)),
                None => None,
            };
            // The server may have been removed or moved while the owner was in
            // the browser.
            let unchanged = match self.get_server(id).await {
                Ok(now) if now.transport == server.transport => Ok(()),
                Ok(_) => Err(McpError::Conflict(
                    "the server was changed during the sign-in; sign in again".into(),
                )),
                Err(error) => Err(error),
            };
            if let Err(error) = unchanged {
                let tokens = (Some(granted.access_token), granted.refresh_token);
                revoke(&net, &client, &record, tokens).await;
                return Err(error);
            }
            sign_ins
                .keep(id, &mut record, granted, None, client.secret.clone())
                .await?;
        }
        if config.auth != HttpAuth::OAuth {
            let patch = McpServerPatch {
                transport: Some(McpTransport::Http(HttpConfig {
                    auth: HttpAuth::OAuth,
                    ..config.clone()
                })),
                ..Default::default()
            };
            self.update_server(id, patch).await?;
        }
        // Tokens of an earlier app registration would otherwise live on unseen.
        // Same app: withdrawing could take the new tokens along.
        if let Some((secrets, old)) = earlier.filter(|(_, old)| old.client_id != record.client_id) {
            match sign_ins.reach(&old, &secrets).await {
                Ok((net, client)) => {
                    let tokens = (Some(secrets.access_token), secrets.refresh_token);
                    revoke(&net, &client, &old, tokens).await;
                }
                Err(error) => {
                    tracing::warn!(%error, "an earlier sign-in could not be withdrawn");
                }
            }
        }
        // Start over with the new token.
        self.disconnect(id).await?;
        self.inner.reset_backoff(id);
        self.inner
            .record(
                id,
                "signed_in",
                format!("Signed in to MCP server {}", server.name),
                json!({ "issuer": record.issuer, "scopes": record.scopes, "by": record.signed_in_by }),
            )
            .await;
        sign_ins
            .status(id)
            .await?
            .ok_or_else(|| McpError::SignIn("the sign-in was not kept".into()))
    }

    async fn in_browser(
        &self,
        id: McpServerId,
        url: &Url,
        request: &SignInRequest,
        open: &(dyn Fn(&str) -> Result<(), OAuthError> + Send + Sync),
    ) -> McpResult<(Net, Discovered, Client, super::Granted, Vec<String>)> {
        let (net, found) = self.discover(url).await?;
        let service = &found.service;
        if service.issuer != request.issuer
            || host_of(&service.authorization_endpoint) != request.page_host
        {
            return Err(McpError::Conflict(
                "the server now names a different sign-in service or page; check it again".into(),
            ));
        }
        let scopes = self.scopes_to_ask(id, &found).await?;
        let port = request.own_client.as_ref().map(|_| OWN_CLIENT_PORT);
        let back = LoopbackReturn::bind(RETURN_PATH, port)
            .await
            .map_err(flow_error)?;
        let redirect_uri = back.redirect_uri();
        let client = match (&request.own_client, &service.registration_endpoint) {
            (Some(own), _) => Client::own(own.id.clone(), own.secret.clone(), service),
            (None, Some(endpoint)) => {
                Client::register(
                    &net,
                    endpoint,
                    &self.inner.config.client_name,
                    &redirect_uri,
                )
                .await?
            }
            (None, None) => {
                return Err(McpError::Invalid(
                    "this sign-in service needs an app you registered there".into(),
                ));
            }
        };
        let (pkce, state) = (
            Pkce::new().map_err(flow_error)?,
            State::new().map_err(flow_error)?,
        );
        let page = sign_in_page(&found, &scopes, &client, &redirect_uri, &pkce, &state);
        open(page.as_str()).map_err(flow_error)?;
        let code = back
            .wait(&state, &request.page, PATIENCE)
            .await
            .and_then(|answer| answer.into_code(&service.issuer, service.iss_promised))
            .map_err(flow_error)?;
        let granted = client
            .exchange_code(&net, &found, &code, &redirect_uri, &pkce)
            .await
            .map_err(|e| match e {
                NotGranted::Refused(reason) => {
                    McpError::SignIn(format!("the sign-in service gave no access: {reason}"))
                }
                NotGranted::Unavailable(error) => error,
            })?;
        Ok((net, found, client, granted, scopes))
    }

    /// Stop waiting for the browser. Does nothing when no sign-in waits.
    pub fn cancel_sign_in(&self, id: McpServerId) {
        if let Some(sign_ins) = self.inner.sign_ins.get()
            && let Some(cancel) = sign_ins.waiting.lock().get(&id)
        {
            cancel.cancel();
        }
    }

    /// Sign out: stop using the tokens, ask the service to withdraw them and
    /// delete them here. They are deleted even when the service cannot be
    /// reached; the report says what it answered.
    pub async fn sign_out(&self, id: McpServerId) -> McpResult<Option<SignOutReport>> {
        let Some(sign_ins) = self.inner.sign_ins.get() else {
            return Ok(None);
        };
        self.cancel_sign_in(id);
        self.disconnect(id).await?;
        let report = {
            let lock = sign_ins.lock(id);
            let _held = lock.lock().await;
            let Some(record) = self.inner.store.sign_in(id).await? else {
                return Ok(None);
            };
            let revocation = match sign_ins.read_secrets(id) {
                Ok(Some(secrets)) => {
                    let reach = sign_ins.reach(&record, &secrets);
                    let work = async {
                        match reach.await {
                            Ok((net, client)) => {
                                let tokens = (
                                    Some(secrets.access_token.clone()),
                                    secrets.refresh_token.clone(),
                                );
                                revoke(&net, &client, &record, tokens).await
                            }
                            Err(error) => {
                                tracing::warn!(%error, "the sign-in service could not be reached to sign out");
                                TokenRevocation::Failed
                            }
                        }
                    };
                    tokio::time::timeout(REVOKE_TIMEOUT, work)
                        .await
                        .unwrap_or(TokenRevocation::Failed)
                }
                Ok(None) => TokenRevocation::NothingToRevoke,
                Err(error) => {
                    tracing::warn!(%error, "the stored sign-in could not be read to sign out");
                    TokenRevocation::Failed
                }
            };
            sign_ins.delete_secrets(id)?;
            self.inner.store.delete_sign_in(id).await?;
            SignOutReport {
                issuer: record.issuer,
                revocation,
            }
        };
        let server = self.get_server(id).await?;
        if let McpTransport::Http(config) = &server.transport
            && config.auth == HttpAuth::OAuth
        {
            let patch = McpServerPatch {
                transport: Some(McpTransport::Http(HttpConfig {
                    auth: HttpAuth::None,
                    ..config.clone()
                })),
                ..Default::default()
            };
            self.update_server(id, patch).await?;
        }
        self.inner
            .record(
                id,
                "signed_out",
                format!("Signed out of MCP server {}", server.name),
                json!({ "issuer": report.issuer, "revocation": report.revocation }),
            )
            .await;
        Ok(Some(report))
    }
}

/// Withdraw the refresh token, then the access token.
async fn revoke(
    net: &Net,
    client: &Client,
    record: &SignInRecord,
    (access, refresh): (Option<String>, Option<String>),
) -> TokenRevocation {
    let Some(endpoint) = &record.revocation_endpoint else {
        return TokenRevocation::NotOffered;
    };
    let endpoint = match net.check("the sign-out address", endpoint) {
        Ok(url) => url,
        Err(error) => {
            tracing::warn!(%error, "a sign-in could not be withdrawn");
            return TokenRevocation::Failed;
        }
    };
    let mut result = TokenRevocation::NothingToRevoke;
    for (token, kind) in [(refresh, "refresh_token"), (access, "access_token")] {
        let Some(token) = token else { continue };
        match client.revoke(net, endpoint.clone(), &token, kind).await {
            Ok(()) if result != TokenRevocation::Failed => result = TokenRevocation::Revoked,
            Ok(()) => {}
            Err(error) => {
                tracing::warn!(%error, kind, "a token could not be withdrawn");
                result = TokenRevocation::Failed;
            }
        }
    }
    result
}
