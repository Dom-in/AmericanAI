//! The four calls to OpenAI's sign-in server: the authorize address, code
//! exchange, refresh and revocation.
//!
//! Request and response bodies hold tokens, so errors carry only OpenAI's
//! error code, never a body.

use super::crypto::Attempt;
use super::tokens::TokenSet;
use super::{APP_NAME, ChatGptEndpoints, REGISTRATION_CLIENT_ID, SCOPES, SignInError};
use crate::error::ProviderError;
use chrono::Utc;
use serde::Deserialize;
use serde_json::Value;
use std::time::Duration;

const TIMEOUT: Duration = Duration::from_secs(30);

/// Codes after which the refresh token is of no use and the user signs in
/// again (errors-and-recovery, "Refresh errors").
const UNUSABLE_REFRESH: &[&str] = &[
    "invalid_grant",
    "invalid_refresh_token",
    "token_expired",
    "refresh_token_expired",
    "refresh_token_invalidated",
    "refresh_token_reused",
];

/// Deliberately not `Debug`.
#[derive(Deserialize)]
pub(super) struct TokenResponse {
    pub access_token: String,
    #[serde(default)]
    pub refresh_token: Option<String>,
    #[serde(default)]
    pub id_token: Option<String>,
    pub expires_in: i64,
    #[serde(default)]
    pub scope: Option<String>,
}

impl TokenResponse {
    pub fn scopes(&self) -> Vec<String> {
        self.scope
            .as_deref()
            .unwrap_or_default()
            .split_whitespace()
            .map(str::to_string)
            .collect()
    }
}

pub(super) enum RefreshError {
    /// The user has to sign in again.
    Unusable(String),
    /// Anything else: the saved tokens are kept.
    Other(ProviderError),
}

#[derive(Clone)]
pub(super) struct OAuth {
    /// Follows no redirect: a token is only ever sent to the fixed address.
    client: reqwest::Client,
    pub endpoints: ChatGptEndpoints,
}

/// A returning account: its issued client id and e-mail.
pub(super) struct Returning {
    pub client_id: String,
    pub email: Option<String>,
    /// Show the permission screen again (the plan was not allowed before).
    pub ask_consent: bool,
}

fn form(pairs: &[(&str, &str)]) -> String {
    let mut url = reqwest::Url::parse("http://form.invalid/").expect("constant URL");
    url.query_pairs_mut().extend_pairs(pairs);
    url.query().unwrap_or_default().to_string()
}

/// OpenAI's error code from a body: letters, digits, `_`, `-` and `.` only.
fn error_code(body: &str) -> Option<String> {
    let v: Value = serde_json::from_str(body).ok()?;
    let code = v["error"]
        .as_str()
        .or_else(|| v["error"]["code"].as_str())
        .or_else(|| v["code"].as_str())?;
    safe_code(code)
}

pub(super) fn safe_code(code: &str) -> Option<String> {
    (!code.is_empty()
        && code.len() <= 80
        && code
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.')))
    .then(|| code.to_string())
}

impl OAuth {
    pub fn new(client: reqwest::Client, endpoints: ChatGptEndpoints) -> Self {
        Self { client, endpoints }
    }

    /// The address to open in the user's browser.
    ///
    /// `id_token_hint` is optional in OpenAI's flow and left out on purpose:
    /// the address is handed to the browser on a command line, where a token
    /// does not belong. The saved e-mail preselects the account instead.
    pub fn authorize_url(
        &self,
        attempt: &Attempt,
        redirect_uri: &str,
        host_id: &str,
        returning: Option<&Returning>,
    ) -> Result<String, SignInError> {
        let mut url = reqwest::Url::parse(&self.endpoints.authorize)
            .map_err(|_| SignInError::BadAnswer("the sign-in address"))?;
        {
            let mut q = url.query_pairs_mut();
            match returning {
                Some(r) => {
                    q.append_pair("client_id", &r.client_id);
                    if let Some(email) = &r.email {
                        q.append_pair("login_hint", email);
                    }
                    if r.ask_consent {
                        q.append_pair("prompt", "consent");
                    }
                }
                None => {
                    q.append_pair("client_id", REGISTRATION_CLIENT_ID);
                    q.append_pair("agent_name_hint", APP_NAME);
                }
            }
            q.append_pair("ext_agent_host_id", host_id)
                .append_pair("response_type", "code")
                .append_pair("redirect_uri", redirect_uri)
                .append_pair("scope", SCOPES)
                .append_pair("resource", &self.endpoints.api)
                .append_pair("state", attempt.state.as_str())
                .append_pair("nonce", &attempt.nonce)
                .append_pair("code_challenge_method", aai_oauth::Pkce::METHOD)
                .append_pair("code_challenge", &attempt.pkce.challenge());
        }
        Ok(url.into())
    }

    async fn post(&self, url: &str, body: String) -> Result<(u16, String), reqwest::Error> {
        let resp = self
            .client
            .post(url)
            .timeout(TIMEOUT)
            .header("content-type", "application/x-www-form-urlencoded")
            .header("accept", "application/json")
            .body(body)
            .send()
            .await
            .map_err(reqwest::Error::without_url)?;
        let status = resp.status().as_u16();
        Ok((
            status,
            resp.text().await.map_err(reqwest::Error::without_url)?,
        ))
    }

    pub async fn exchange(
        &self,
        client_id: &str,
        code: &str,
        verifier: &str,
        redirect_uri: &str,
    ) -> Result<TokenResponse, SignInError> {
        let body = form(&[
            ("grant_type", "authorization_code"),
            ("client_id", client_id),
            ("code", code),
            ("code_verifier", verifier),
            ("redirect_uri", redirect_uri),
            ("resource", &self.endpoints.api),
        ]);
        let (status, text) = self
            .post(&self.endpoints.token, body)
            .await
            .map_err(|e| SignInError::Network(e.to_string()))?;
        if status != 200 {
            return Err(SignInError::Refused(
                error_code(&text).unwrap_or_else(|| format!("HTTP {status}")),
            ));
        }
        // The parse error could quote the body, so it is not passed on.
        serde_json::from_str(&text).map_err(|_| SignInError::BadAnswer("the token response"))
    }

    pub async fn refresh(
        &self,
        client_id: &str,
        refresh_token: &str,
    ) -> Result<TokenResponse, RefreshError> {
        // No `scope`: that keeps the permissions the user granted.
        let body = form(&[
            ("grant_type", "refresh_token"),
            ("client_id", client_id),
            ("refresh_token", refresh_token),
            ("resource", &self.endpoints.api),
        ]);
        let (status, text) = self
            .post(&self.endpoints.token, body)
            .await
            .map_err(|e| RefreshError::Other(e.into()))?;
        if status == 200 {
            return serde_json::from_str(&text).map_err(|_| {
                RefreshError::Other(ProviderError::Decode(
                    "OpenAI's answer to the token renewal could not be read".into(),
                ))
            });
        }
        let code = error_code(&text);
        if let Some(code) = code.as_deref().filter(|c| UNUSABLE_REFRESH.contains(c)) {
            return Err(RefreshError::Unusable(code.to_string()));
        }
        let code = code.unwrap_or_else(|| format!("HTTP {status}"));
        Err(RefreshError::Other(ProviderError::Server {
            status,
            message: format!("the ChatGPT sign-in could not be renewed ({code})"),
        }))
    }

    /// True when OpenAI confirmed it. Three tries on network failures and 5xx.
    pub async fn revoke(&self, client_id: &str, refresh_token: &str) -> bool {
        let body = form(&[
            ("token", refresh_token),
            ("token_type_hint", "refresh_token"),
            ("client_id", client_id),
        ]);
        for wait_ms in [0u64, 500, 1500] {
            tokio::time::sleep(Duration::from_millis(wait_ms)).await;
            match self.post(&self.endpoints.revoke, body.clone()).await {
                Ok((200, _)) => return true,
                Ok((s, _)) if s < 500 => {
                    tracing::warn!(status = s, "OpenAI did not confirm the sign-out");
                    return false;
                }
                Ok((s, _)) => tracing::warn!(status = s, "sign-out at OpenAI failed"),
                Err(e) => tracing::warn!(error = %e, "sign-out at OpenAI failed"),
            }
        }
        false
    }

    pub async fn jwks(&self) -> Result<Value, SignInError> {
        let net = |e: reqwest::Error| SignInError::Network(e.without_url().to_string());
        let resp = self
            .client
            .get(&self.endpoints.jwks)
            .timeout(TIMEOUT)
            .send()
            .await
            .map_err(net)?;
        if resp.status() != 200 {
            return Err(SignInError::BadAnswer("the published keys"));
        }
        resp.json().await.map_err(net)
    }
}

impl TokenSet {
    /// `previous` fills in a refresh token the server did not replace.
    pub(super) fn from_response(r: TokenResponse, previous: Option<&TokenSet>) -> Option<Self> {
        Some(Self {
            refresh_token: r
                .refresh_token
                .or_else(|| previous.map(|p| p.refresh_token.clone()))?,
            access_token: r.access_token,
            // A nonsense lifetime must not disable renewal.
            expires_at: Utc::now().timestamp() + r.expires_in.clamp(0, 24 * 3600),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn form_encodes_reserved_characters() {
        assert_eq!(
            form(&[("a", "x&y=z+1"), ("b", "ą")]),
            "a=x%26y%3Dz%2B1&b=%C4%85"
        );
    }

    #[test]
    fn error_codes_are_read_in_every_shape_and_nothing_else_is() {
        assert_eq!(
            error_code(r#"{"error":"invalid_grant","error_description":"secret"}"#).as_deref(),
            Some("invalid_grant")
        );
        assert_eq!(
            error_code(r#"{"error":{"code":"refresh_token_reused"}}"#).as_deref(),
            Some("refresh_token_reused")
        );
        assert_eq!(error_code(r#"{"error":"has spaces and <b>"}"#), None);
        assert_eq!(error_code("not json"), None);
    }
}
