//! Browser sign-in for remote servers, following the MCP authorisation
//! specification of 2026-07-28
//! (<https://modelcontextprotocol.io/specification/2026-07-28/basic/authorization>).
//!
//! * The server names its sign-in service; every address it gives is checked
//!   (`net`) and the service's metadata must name itself correctly and offer
//!   PKCE with `S256` (`discovery`).
//! * The page opens in the owner's own browser and the answer comes back to
//!   127.0.0.1 (`aai_oauth`).
//! * Tokens and client secrets live only in the operating system's credential
//!   store. The database has the facts in `SignInRecord`. Nothing of a token
//!   appears in errors, logs or events.
//! * A token is sent only to the address it was issued for, in the
//!   `Authorization` header, and is renewed shortly before it runs out or
//!   when the server refuses it.
//!
//! Not supported: Client ID Metadata Documents (they need an address we
//! host), and servers of the 2025-03-26 revision that have no protected
//! resource metadata.

pub(crate) mod challenge;
mod client;
mod discovery;
mod net;
mod sign_in;

pub use client::ClientAuth;
pub use sign_in::{OwnClient, SignInPlan, SignInRequest, SignOutReport, TokenRevocation};

use crate::config::McpServerId;
use crate::error::{McpError, McpResult};
use crate::manager::record_event;
use crate::store::{McpStore, SignInRecord};
use crate::transport::http::BearerSource;
use aai_core::EventBus;
use aai_gateway::SecretStore;
use aai_gateway::secrets::{delete_long, get_long, set_long};
use async_trait::async_trait;
use chrono::{DateTime, TimeDelta, Utc};
use client::{Client, Granted, NotGranted};
use net::Net;
use parking_lot::Mutex;
use reqwest::Url;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;
use tokio_util::sync::CancellationToken;

/// Renew this long before the token runs out, so a call does not race it.
const RENEW_EARLY: TimeDelta = TimeDelta::seconds(60);

/// Where a server's sign-in stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SignInState {
    SignedIn,
    /// The server asked for more rights than were given.
    NeedsMoreAccess,
    /// It ran out and cannot be renewed, or the tokens are not on this computer.
    Ended,
}

/// A sign-in, for display. No secrets.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SignInStatus {
    pub state: SignInState,
    /// The sign-in service's address.
    pub issuer: String,
    /// Rights given, in the service's own words: untrusted.
    pub scopes: Vec<String>,
    pub missing_scopes: Vec<String>,
    pub signed_in_by: String,
    pub signed_in_at: DateTime<Utc>,
}

/// The secret half of a sign-in, as kept in the credential store.
#[derive(Serialize, Deserialize)]
struct Secrets {
    access_token: String,
    refresh_token: Option<String>,
    client_secret: Option<String>,
}

fn secret_name(id: McpServerId) -> String {
    format!("mcp.oauth.{id}")
}

fn store_error(e: aai_gateway::SecretError) -> McpError {
    McpError::Secret(e.to_string())
}

/// Every sign-in of the installation.
pub(crate) struct SignIns {
    store: McpStore,
    bus: EventBus,
    vault: Arc<dyn SecretStore>,
    connect_timeout: Duration,
    /// Held while a server's tokens are read, renewed, replaced or deleted.
    /// Refresh tokens work once, so two renewals must never run together.
    locks: Mutex<HashMap<McpServerId, Arc<tokio::sync::Mutex<()>>>>,
    /// Sign-ins waiting for the browser.
    waiting: Mutex<HashMap<McpServerId, CancellationToken>>,
}

impl SignIns {
    pub fn new(
        store: McpStore,
        bus: EventBus,
        vault: Arc<dyn SecretStore>,
        connect_timeout: Duration,
    ) -> Self {
        Self {
            store,
            bus,
            vault,
            connect_timeout,
            locks: Mutex::default(),
            waiting: Mutex::default(),
        }
    }

    fn lock(&self, id: McpServerId) -> Arc<tokio::sync::Mutex<()>> {
        self.locks.lock().entry(id).or_default().clone()
    }

    fn read_secrets(&self, id: McpServerId) -> McpResult<Option<Secrets>> {
        let Some(text) = get_long(&*self.vault, &secret_name(id)).map_err(store_error)? else {
            return Ok(None);
        };
        // The parse error could quote the text.
        serde_json::from_str(&text)
            .map(Some)
            .map_err(|_| McpError::Secret("the stored sign-in is damaged".into()))
    }

    fn write_secrets(&self, id: McpServerId, secrets: &Secrets) -> McpResult<()> {
        let text = serde_json::to_string(secrets)
            .map_err(|_| McpError::Secret("the sign-in could not be stored".into()))?;
        set_long(&*self.vault, &secret_name(id), &text).map_err(store_error)
    }

    fn delete_secrets(&self, id: McpServerId) -> McpResult<()> {
        delete_long(&*self.vault, &secret_name(id)).map_err(store_error)
    }

    pub async fn status(&self, id: McpServerId) -> McpResult<Option<SignInStatus>> {
        let Some(r) = self.store.sign_in(id).await? else {
            return Ok(None);
        };
        // After a restore on another computer the facts are here, the tokens are not.
        let here = matches!(self.vault.get(&secret_name(id)), Ok(Some(_)));
        Ok(Some(SignInStatus {
            state: if r.ended || !here {
                SignInState::Ended
            } else if r.missing_scopes.is_empty() {
                SignInState::SignedIn
            } else {
                SignInState::NeedsMoreAccess
            },
            issuer: r.issuer,
            scopes: r.scopes,
            missing_scopes: r.missing_scopes,
            signed_in_by: r.signed_in_by,
            signed_in_at: r.signed_in_at,
        }))
    }

    /// A token for `server_url`, renewed if needed. `refused` is a token the
    /// server has just answered with 401.
    async fn token(
        &self,
        id: McpServerId,
        server_url: &str,
        refused: Option<&str>,
    ) -> McpResult<String> {
        let lock = self.lock(id);
        let _held = lock.lock().await;
        let record = self.store.sign_in(id).await?;
        let Some(record) = record.filter(|r| !r.ended && r.server_url == server_url) else {
            return Err(McpError::SignInNeeded);
        };
        let Some(secrets) = self.read_secrets(id)? else {
            return Err(McpError::SignInNeeded);
        };
        let now = aai_core::now();
        let refused = refused == Some(secrets.access_token.as_str());
        let left = record.expires_at.map(|at| at - now);
        if !refused && left.is_none_or(|left| left > RENEW_EARLY) {
            return Ok(secrets.access_token);
        }
        // Not yet refused and not yet run out: good enough if renewing fails.
        let still_good = !refused && left.is_some_and(|left| left > TimeDelta::zero());
        match self.renew(id, &record, &secrets).await {
            Ok(token) => Ok(token),
            Err(_) if still_good => Ok(secrets.access_token),
            Err(NotGranted::Unavailable(error)) => Err(error),
            Err(NotGranted::Refused(reason)) => {
                self.end(id, record, &reason).await?;
                Err(McpError::SignInNeeded)
            }
        }
    }

    async fn renew(
        &self,
        id: McpServerId,
        record: &SignInRecord,
        secrets: &Secrets,
    ) -> Result<String, NotGranted> {
        let Some(refresh_token) = &secrets.refresh_token else {
            return Err(NotGranted::Refused("the sign-in ran out".into()));
        };
        let unavailable = NotGranted::Unavailable;
        let (net, client) = self.reach(record, secrets).await.map_err(unavailable)?;
        let endpoint = net
            .check("the token address", &record.token_endpoint)
            .map_err(unavailable)?;
        let granted = client
            .refresh(&net, endpoint, refresh_token, &record.resource)
            .await?;
        let token = granted.access_token.clone();
        let mut record = record.clone();
        self.keep(
            id,
            &mut record,
            granted,
            secrets.refresh_token.clone(),
            secrets.client_secret.clone(),
        )
        .await
        .map_err(unavailable)?;
        Ok(token)
    }

    /// Store what was granted: secrets first, then the facts.
    async fn keep(
        &self,
        id: McpServerId,
        record: &mut SignInRecord,
        granted: Granted,
        earlier_refresh: Option<String>,
        client_secret: Option<String>,
    ) -> McpResult<()> {
        self.write_secrets(
            id,
            &Secrets {
                access_token: granted.access_token,
                // Services that do not rotate it send none.
                refresh_token: granted.refresh_token.or(earlier_refresh),
                client_secret,
            },
        )?;
        record.expires_at = granted
            .expires_in
            .and_then(|s| TimeDelta::try_seconds(i64::try_from(s).ok()?))
            .and_then(|d| aai_core::now().checked_add_signed(d));
        if let Some(scopes) = granted.scopes {
            record.scopes = scopes;
        }
        self.store.save_sign_in(id, record).await
    }

    async fn reach(&self, record: &SignInRecord, secrets: &Secrets) -> McpResult<(Net, Client)> {
        let server = Url::parse(&record.server_url)
            .map_err(|e| McpError::Invalid(format!("server URL: {e}")))?;
        let net = Net::for_server(&server, self.connect_timeout).await?;
        let client = Client {
            id: record.client_id.clone(),
            secret: secrets.client_secret.clone(),
            auth: record.client_auth,
        };
        Ok((net, client))
    }

    async fn end(&self, id: McpServerId, mut record: SignInRecord, reason: &str) -> McpResult<()> {
        record.ended = true;
        self.store.save_sign_in(id, &record).await?;
        self.delete_secrets(id)?;
        record_event(
            &self.store,
            &self.bus,
            id,
            "sign_in_ended",
            "An MCP server needs a new sign-in".into(),
            json!({ "issuer": record.issuer, "reason": reason }),
        )
        .await;
        Ok(())
    }

    async fn note_missing(&self, id: McpServerId, scopes: Vec<String>) -> McpResult<()> {
        let lock = self.lock(id);
        let _held = lock.lock().await;
        let Some(mut record) = self.store.sign_in(id).await? else {
            return Ok(());
        };
        let before = record.missing_scopes.len();
        for scope in scopes {
            if !record.scopes.contains(&scope)
                && !record.missing_scopes.contains(&scope)
                && record.missing_scopes.len() < 100
            {
                record.missing_scopes.push(scope);
            }
        }
        if record.missing_scopes.len() == before {
            return Ok(());
        }
        self.store.save_sign_in(id, &record).await?;
        record_event(
            &self.store,
            &self.bus,
            id,
            "sign_in_needs_more_access",
            "An MCP server asks for more access".into(),
            json!({ "missing_scopes": record.missing_scopes }),
        )
        .await;
        Ok(())
    }
}

/// One server's tokens, for its HTTP transport.
pub(crate) struct ServerTokens {
    pub sign_ins: Arc<SignIns>,
    pub id: McpServerId,
    pub server_url: String,
}

#[async_trait]
impl BearerSource for ServerTokens {
    async fn token(&self, refused: Option<&str>) -> McpResult<String> {
        let (sign_ins, id, url) = (self.sign_ins.clone(), self.id, self.server_url.clone());
        let refused = refused.map(str::to_string);
        // In its own task: a cancelled call must not stop a renewal halfway,
        // which would lose the new refresh token after the old one was used.
        tokio::spawn(async move { sign_ins.token(id, &url, refused.as_deref()).await })
            .await
            .map_err(|e| McpError::SignIn(format!("renewing the sign-in failed: {e}")))?
    }

    async fn more_scopes_needed(&self, scopes: Vec<String>) {
        if let Err(error) = self.sign_ins.note_missing(self.id, scopes).await {
            tracing::error!(%error, server = %self.id, "could not note the access an MCP server asks for");
        }
    }
}
