//! "ChatGPT plan" accounts: OpenAI's official "Sign in with ChatGPT" for
//! locally run apps, with the user's permission to use their ChatGPT plan.
//!
//! This is not an OpenAI API key and not the Codex CLI. The app registers
//! itself during the user's own browser sign-in and gets tokens issued to
//! *this app*; it never reads another program's tokens, cookies or files.
//!
//! Rules followed (read 2026-12-20, quoted in the pull request):
//! - <https://developers.openai.com/siwc/token-sharing-open-source/sign-in>:
//!   system browser, PKCE S256, `http://127.0.0.1:{port}/auth/callback`, ID
//!   token checked against OpenAI's published keys.
//! - `.../profiles-and-sessions`: one refresh at a time, the replacement
//!   refresh token is kept, sign-out revokes.
//! - `.../errors-and-recovery`: no other way to pay is tried on an error.
//! - <https://openai.com/policies/sign-in-with-chatgpt-terms/>: tokens stay
//!   on this computer, no account rotation or pooling, background use only
//!   after express consent.
//!
//! Tokens live in the OS credential store only. The database holds the
//! account's e-mail, the client id OpenAI issued, the granted scopes and the
//! owner's choices; nothing in it can be used to sign in.

mod crypto;
mod id_token;
mod oauth;
mod service;
mod store;
mod tokens;

pub use service::{FinishPage, PlanAccount, PlanState, PreparedSignIn, SignOutReport};
pub use store::PlanRecord;

pub(crate) use service::{ChatGptPlans, SignedIn};
pub(crate) use tokens::TokenSource;

use serde::Serialize;

/// Where the user reviews and limits what apps use of their plan.
pub const USAGE_SETTINGS_URL: &str = "https://chatgpt.com/settings/usage";

/// The app's name as OpenAI shows it during sign-in (`agent_name_hint`).
pub const APP_NAME: &str = "AmericanAI";

/// Client id that starts a first registration. Never stored, never used to
/// exchange a code: the callback supplies the issued one.
pub(crate) const REGISTRATION_CLIENT_ID: &str = "dynamic_agent_client";

/// The permission that allows using the ChatGPT plan. An ID token without it
/// is a sign-in, not a permission to send requests.
pub(crate) const PLAN_SCOPE: &str = "chatgpt.tokens.use.direct";

pub(crate) const SCOPES: &str =
    "openid profile email offline_access resource.invoke chatgpt.tokens.use.direct";

/// The fixed addresses of the flow. They are constants, not read from the
/// network, the database or a model, so nothing can redirect a token.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ChatGptEndpoints {
    pub issuer: String,
    pub authorize: String,
    pub token: String,
    pub revoke: String,
    pub jwks: String,
    /// Responses API base; also the OAuth `resource`.
    pub api: String,
}

impl Default for ChatGptEndpoints {
    fn default() -> Self {
        Self {
            issuer: "https://auth.openai.com".into(),
            authorize: "https://auth.openai.com/api/accounts/authorize".into(),
            token: "https://auth.openai.com/api/accounts/oauth/token".into(),
            revoke: "https://auth.openai.com/api/accounts/oauth/revoke".into(),
            jwks: "https://auth.openai.com/.well-known/jwks.json".into(),
            api: "https://api.openai.com/v1".into(),
        }
    }
}

impl ChatGptEndpoints {
    /// The same paths on a test server. Only a loopback address is accepted.
    pub fn on_loopback(base: &str) -> Option<Self> {
        let url = reqwest::Url::parse(base).ok()?;
        if !crate::error::is_loopback(&url) {
            return None;
        }
        let b = base.trim_end_matches('/');
        Some(Self {
            issuer: b.to_string(),
            authorize: format!("{b}/api/accounts/authorize"),
            token: format!("{b}/api/accounts/oauth/token"),
            revoke: format!("{b}/api/accounts/oauth/revoke"),
            jwks: format!("{b}/.well-known/jwks.json"),
            api: format!("{b}/v1"),
        })
    }
}

/// Why a sign-in did not end in a usable account. The messages are shown to
/// the user; none of them carries a code, a token or an address.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SignInError {
    #[error("the sign-in was cancelled")]
    Cancelled,
    #[error("the sign-in was not finished in time; start it again")]
    TimedOut,
    #[error("another ChatGPT sign-in is already open in your browser; finish or cancel it first")]
    AlreadyRunning,
    #[error("you did not allow the sign-in")]
    Declined,
    #[error(
        "this is a different ChatGPT account from the one you chose to sign in to again; nothing was changed"
    )]
    DifferentAccount,
    #[error("OpenAI did not finish the registration of this app; start the sign-in again")]
    RegistrationIncomplete,
    #[error("OpenAI refused the sign-in ({0})")]
    Refused(String),
    #[error("the identity OpenAI returned could not be verified: {0}")]
    BadIdentity(&'static str),
    #[error("OpenAI could not be reached: {0}")]
    Network(String),
    #[error("OpenAI's answer could not be read: {0}")]
    BadAnswer(&'static str),
    #[error("the local address for the browser's answer could not be opened: {0}")]
    Listener(String),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_endpoints_must_be_on_this_computer() {
        assert!(ChatGptEndpoints::on_loopback("http://127.0.0.1:9").is_some());
        assert!(ChatGptEndpoints::on_loopback("https://auth.example.com").is_none());
        assert!(ChatGptEndpoints::on_loopback("http://127.0.0.1.example.com").is_none());
    }

    #[test]
    fn production_addresses_are_openai_over_https() {
        let e = ChatGptEndpoints::default();
        for u in [
            &e.issuer,
            &e.authorize,
            &e.token,
            &e.revoke,
            &e.jwks,
            &e.api,
        ] {
            let url = reqwest::Url::parse(u).unwrap();
            assert_eq!(url.scheme(), "https");
            assert!(url.host_str().unwrap().ends_with(".openai.com"), "{u}");
        }
    }
}
