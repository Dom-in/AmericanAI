//! What the application says to a sign-in service: who it is, a code or
//! refresh token for an access token, and that a token is no longer wanted.

use super::challenge::scopes;
use super::discovery::{Discovered, Service};
use super::net::Net;
use crate::error::{McpError, McpResult};
use crate::sanitize::sanitize_line;
use aai_oauth::{Pkce, State};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use reqwest::Url;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::fmt;

/// How the application proves itself at the token address.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClientAuth {
    /// Public client: PKCE only.
    None,
    Basic,
    Post,
}

/// The application as one sign-in service knows it.
#[derive(Clone)]
pub(super) struct Client {
    pub id: String,
    pub secret: Option<String>,
    pub auth: ClientAuth,
}

impl fmt::Debug for Client {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Client")
            .field("id", &self.id)
            .field("auth", &self.auth)
            .finish_non_exhaustive()
    }
}

fn encoded(text: &str) -> String {
    url::form_urlencoded::byte_serialize(text.as_bytes()).collect()
}

impl Client {
    /// A client the owner registered with the service.
    pub fn own(id: String, secret: Option<String>, service: &Service) -> Self {
        let post_only = service.auth_methods.as_ref().is_some_and(|m| {
            m.iter().any(|m| m == "client_secret_post")
                && !m.iter().any(|m| m == "client_secret_basic")
        });
        let auth = match (&secret, post_only) {
            (None, _) => ClientAuth::None,
            (Some(_), true) => ClientAuth::Post,
            (Some(_), false) => ClientAuth::Basic,
        };
        Self { id, secret, auth }
    }

    /// Dynamic client registration (RFC 7591) for this one return address.
    pub async fn register(
        net: &Net,
        endpoint: &Url,
        name: &str,
        redirect_uri: &str,
    ) -> McpResult<Self> {
        let body = json!({
            "client_name": name,
            "application_type": "native",
            "redirect_uris": [redirect_uri],
            "grant_types": ["authorization_code", "refresh_token"],
            "response_types": ["code"],
            "token_endpoint_auth_method": "none",
        });
        let (status, answer) = net.post_json(endpoint.clone(), &body).await?;
        let answer = answer.unwrap_or_default();
        let field = |name: &str| {
            answer
                .get(name)
                .and_then(Value::as_str)
                .filter(|v| !v.is_empty() && v.len() <= 4096)
                .map(str::to_string)
        };
        let (true, Some(id)) = ((200..300).contains(&status), field("client_id")) else {
            return Err(McpError::SignIn(format!(
                "the sign-in service did not accept AmericanAI as an app ({})",
                reason(status, &answer)
            )));
        };
        let secret = field("client_secret");
        let auth = match (field("token_endpoint_auth_method").as_deref(), &secret) {
            (Some("client_secret_post"), Some(_)) => ClientAuth::Post,
            (Some("none"), _) | (_, None) => ClientAuth::None,
            (_, Some(_)) => ClientAuth::Basic,
        };
        Ok(Self {
            id,
            secret: secret.filter(|_| auth != ClientAuth::None),
            auth,
        })
    }

    /// POST a form with this client's proof added.
    async fn post(
        &self,
        net: &Net,
        endpoint: Url,
        mut form: Vec<(&str, &str)>,
    ) -> McpResult<(u16, Option<Value>)> {
        let secret = self.secret.as_deref().unwrap_or_default();
        let mut basic = None;
        match self.auth {
            ClientAuth::None => form.push(("client_id", &self.id)),
            ClientAuth::Post => {
                form.push(("client_id", &self.id));
                form.push(("client_secret", secret));
            }
            // RFC 6749, section 2.3.1: each half is form-encoded first.
            ClientAuth::Basic => {
                basic = Some(STANDARD.encode(format!("{}:{}", encoded(&self.id), encoded(secret))));
            }
        }
        net.post_form(endpoint, &form, basic.as_deref()).await
    }
}

/// A short reason from an error answer; the service's text is untrusted.
fn reason(status: u16, answer: &Value) -> String {
    let text = |name: &str| answer.get(name).and_then(Value::as_str);
    match (text("error"), text("error_description")) {
        (Some(code), Some(text)) => {
            format!("{}: {}", sanitize_line(code, 60), sanitize_line(text, 200))
        }
        (Some(code), None) => sanitize_line(code, 60),
        _ => format!("HTTP {status}"),
    }
}

/// The address of the sign-in page for one attempt.
pub(super) fn sign_in_page(
    found: &Discovered,
    scopes: &[String],
    client: &Client,
    redirect_uri: &str,
    pkce: &Pkce,
    state: &State,
) -> Url {
    let mut url = found.service.authorization_endpoint.clone();
    {
        let mut query = url.query_pairs_mut();
        query
            .append_pair("response_type", "code")
            .append_pair("client_id", &client.id)
            .append_pair("redirect_uri", redirect_uri)
            .append_pair("code_challenge", &pkce.challenge())
            .append_pair("code_challenge_method", Pkce::METHOD)
            .append_pair("state", state.as_str())
            .append_pair("resource", &found.resource);
        if !scopes.is_empty() {
            query.append_pair("scope", &scopes.join(" "));
        }
    }
    url
}

/// A successful token answer.
pub(super) struct Granted {
    pub access_token: String,
    pub refresh_token: Option<String>,
    pub expires_in: Option<u64>,
    /// `None`: as requested.
    pub scopes: Option<Vec<String>>,
}

/// Why no token was given.
pub(super) enum NotGranted {
    /// The service said no: trying the same again will not help.
    Refused(String),
    /// Could not be reached, or had a fault of its own.
    Unavailable(McpError),
}

impl Client {
    pub async fn exchange_code(
        &self,
        net: &Net,
        found: &Discovered,
        code: &str,
        redirect_uri: &str,
        pkce: &Pkce,
    ) -> Result<Granted, NotGranted> {
        let form = vec![
            ("grant_type", "authorization_code"),
            ("code", code),
            ("redirect_uri", redirect_uri),
            ("code_verifier", pkce.verifier()),
            ("resource", found.resource.as_str()),
        ];
        self.token(net, found.service.token_endpoint.clone(), form)
            .await
    }

    pub async fn refresh(
        &self,
        net: &Net,
        endpoint: Url,
        refresh_token: &str,
        resource: &str,
    ) -> Result<Granted, NotGranted> {
        let form = vec![
            ("grant_type", "refresh_token"),
            ("refresh_token", refresh_token),
            ("resource", resource),
        ];
        self.token(net, endpoint, form).await
    }

    async fn token(
        &self,
        net: &Net,
        endpoint: Url,
        form: Vec<(&str, &str)>,
    ) -> Result<Granted, NotGranted> {
        let (status, answer) = self
            .post(net, endpoint, form)
            .await
            .map_err(NotGranted::Unavailable)?;
        let answer = answer.unwrap_or_default();
        let unusable = |why: String| NotGranted::Unavailable(McpError::SignIn(why));
        if !(200..300).contains(&status) {
            // Only the service's own "no" (RFC 6749, section 5.2) counts as
            // one. A proxy or hotel login page must not end a sign-in.
            let said_no = (400..500).contains(&status)
                && status != 429
                && answer.get("error").is_some_and(Value::is_string);
            let reason = reason(status, &answer);
            return Err(if said_no {
                NotGranted::Refused(reason)
            } else {
                unusable(format!("the sign-in service has a problem ({reason})"))
            });
        }
        let field = |name: &str| {
            answer
                .get(name)
                .and_then(Value::as_str)
                .filter(|v| !v.is_empty())
                .map(str::to_string)
        };
        let is_bearer = field("token_type").is_some_and(|t| t.eq_ignore_ascii_case("bearer"));
        let access_token = field("access_token")
            .filter(|t| is_bearer && t.bytes().all(|b| b.is_ascii_graphic()))
            .ok_or_else(|| unusable("the sign-in service sent no usable token".into()))?;
        Ok(Granted {
            access_token,
            refresh_token: field("refresh_token"),
            expires_in: answer.get("expires_in").and_then(Value::as_u64),
            scopes: field("scope").map(|s| scopes(&s)),
        })
    }

    /// Tell the service a token is no longer wanted (RFC 7009).
    pub async fn revoke(&self, net: &Net, endpoint: Url, token: &str, kind: &str) -> McpResult<()> {
        let form = vec![("token", token), ("token_type_hint", kind)];
        let (status, answer) = self.post(net, endpoint, form).await?;
        if (200..300).contains(&status) {
            return Ok(());
        }
        Err(McpError::SignIn(reason(
            status,
            &answer.unwrap_or_default(),
        )))
    }
}
