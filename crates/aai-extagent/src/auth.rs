//! How a vendor CLI is signed in.
//!
//! Two modes, and each spec declares which of them the vendor's terms allow
//! (see `docs/integrations/MUST_SUPPORT.md`). A mode marked not allowed is
//! refused in code, with the reason shown to the owner.
//!
//! * [`AuthMode::VendorLogin`]: the vendor's official CLI holds the login
//!   (for example a subscription signed in on the vendor's website). AmericanAI
//!   only opens the CLI's own login command in a visible terminal window and
//!   asks the CLI's own status command whether it is signed in. AmericanAI
//!   never reads, copies, parses or moves the CLI's token or cookie files, and
//!   the environment it gives the CLI keeps the profile variables
//!   (USERPROFILE, APPDATA, LOCALAPPDATA, HOME) the CLI needs to find its own
//!   login.
//! * [`AuthMode::ApiKey`]: the key lives in AmericanAI's secret store (the OS
//!   credential store) and is handed to the CLI only through the vendor's
//!   documented environment variable, in the child's environment, for that
//!   one process.

use crate::error::{ExtAgentError, ExtResult};
use crate::spec::{validate_env_name, validate_template};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuthMode {
    VendorLogin,
    ApiKey,
}

impl AuthMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::VendorLogin => "sign-in through the vendor's own CLI",
            Self::ApiKey => "API key",
        }
    }
}

/// Whether the vendor's terms allow a mode for this CLI. Only `Allowed`
/// may be used; `Unclear` ("ask the vendor") is refused like `NotAllowed`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum Allowance {
    Allowed,
    NotAllowed {
        reason: String,
    },
    /// The vendor has not confirmed it; shown as "Unclear (ask vendor)".
    Unclear {
        reason: String,
    },
}

impl Allowance {
    /// The refusal text, or `None` when allowed.
    pub fn refusal(&self) -> Option<String> {
        match self {
            Self::Allowed => None,
            Self::NotAllowed { reason } => Some(reason.clone()),
            Self::Unclear { reason } => Some(format!("Unclear (ask vendor): {reason}")),
        }
    }
}

/// The CLI's own interactive login, opened in a visible terminal window.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LoginCommand {
    /// Arguments after the executable (`["auth", "login"]`, or `[]` for CLIs
    /// whose login is a command typed inside the session). No placeholders.
    pub args: Vec<String>,
    /// What the owner does in the window ("type /login and follow the
    /// browser sign-in").
    pub instructions: String,
}

/// The CLI's own documented "am I signed in?" command, or a harmless
/// documented call. Only its exit code and the presence of the markers are
/// used; the output is not stored or shown to any model.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StatusCheck {
    pub args: Vec<String>,
    /// Exit codes that mean signed in (usually `[0]`).
    pub signed_in_exit_codes: Vec<i32>,
    /// If set, stdout/stderr must also contain this to count as signed in.
    #[serde(default)]
    pub signed_in_marker: Option<String>,
    /// If found in stdout/stderr, the CLI is not signed in whatever the exit code.
    #[serde(default)]
    pub signed_out_marker: Option<String>,
    pub timeout_secs: u64,
}

/// Where the ApiKey mode gets its key and how the CLI receives it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApiKeyConfig {
    /// The vendor's documented variable (`ANTHROPIC_API_KEY`, `GEMINI_API_KEY`).
    pub env_var: String,
    /// Reference into AmericanAI's secret store; never the key itself.
    pub secret_ref: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthConfig {
    /// The mode the owner selected.
    pub mode: AuthMode,
    /// What the vendor's terms allow, per mode.
    pub vendor_login: Allowance,
    pub api_key: Allowance,
    /// Where the allowance came from (terms URL or MUST_SUPPORT.md section).
    #[serde(default)]
    pub terms_source: String,
    #[serde(default)]
    pub login: Option<LoginCommand>,
    #[serde(default)]
    pub status: Option<StatusCheck>,
    #[serde(default)]
    pub key: Option<ApiKeyConfig>,
}

fn invalid(msg: impl Into<String>) -> ExtAgentError {
    ExtAgentError::InvalidSpec(msg.into())
}

impl AuthConfig {
    pub fn allowance(&self, mode: AuthMode) -> &Allowance {
        match mode {
            AuthMode::VendorLogin => &self.vendor_login,
            AuthMode::ApiKey => &self.api_key,
        }
    }

    /// Refuse a mode the vendor's terms do not allow.
    pub fn ensure_allowed(&self, mode: AuthMode, agent: &str) -> ExtResult<()> {
        match self.allowance(mode).refusal() {
            None => Ok(()),
            Some(reason) => Err(ExtAgentError::AuthNotAllowed {
                agent: agent.to_string(),
                mode: mode.label(),
                reason,
            }),
        }
    }

    pub(crate) fn validate(&self, passthrough: &[String]) -> ExtResult<()> {
        for allowance in [&self.vendor_login, &self.api_key] {
            if let Allowance::NotAllowed { reason } | Allowance::Unclear { reason } = allowance
                && reason.trim().is_empty()
            {
                return Err(invalid("a mode marked not allowed or unclear must say why"));
            }
        }
        if let Some(login) = &self.login {
            validate_template(&login.args, false, "login.args")?;
        }
        if let Some(status) = &self.status {
            validate_template(&status.args, false, "status.args")?;
            if status.signed_in_exit_codes.is_empty() {
                return Err(invalid(
                    "status check needs at least one signed-in exit code",
                ));
            }
            if !(1..=120).contains(&status.timeout_secs) {
                return Err(invalid("status check timeout must be 1-120 seconds"));
            }
        }
        if let Some(key) = &self.key {
            validate_env_name(&key.env_var)?;
            if passthrough
                .iter()
                .any(|n| n.eq_ignore_ascii_case(&key.env_var))
            {
                return Err(invalid(
                    "the API key variable must not also be a pass-through variable",
                ));
            }
            if key.secret_ref.trim().is_empty() || key.secret_ref.len() > 256 {
                return Err(invalid("API key secret reference must be 1-256 characters"));
            }
        }
        if self.mode == AuthMode::ApiKey && self.key.is_none() {
            return Err(invalid(
                "API key mode needs the vendor's key variable and a secret reference",
            ));
        }
        Ok(())
    }
}
