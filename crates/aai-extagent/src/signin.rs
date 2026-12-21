//! Signing in to a vendor's own app with one click.
//!
//! AmericanAI offers no sign-in of its own. It starts the vendor's unmodified
//! program with that program's documented login command; the program opens the
//! vendor's website in the owner's normal browser and keeps the login itself.
//! Afterwards the program's documented status command says whether it worked.
//!
//! * The login's output goes to the null device. It can hold a one-time link
//!   or the account's email address, so it is never read, stored or logged.
//! * Of the status output only the documented fields in [`AccountState`] are
//!   kept; the rest is dropped before this module returns.
//! * If the vendor's page shows a code to paste back, the owner pastes it into
//!   the vendor's own window ([`SignInVia::Window`]), never into AmericanAI.
//! * Waiting is bounded, and Cancel ends only the program: the browser the
//!   owner signed in with stays open.
//!
//! [`SignInProfile`]s are fixed data reviewed by a person (see
//! `docs/integrations/MUST_SUPPORT.md`). A vendor whose terms do not allow
//! this has no profile.

use crate::auth::AuthMode;
use crate::connect::{path_var, probe_cwd, probe_plan};
use crate::env::{build_env, process_env};
use crate::error::{ExtAgentError, ExtResult};
use crate::launch::{ExitKind, launch};
use crate::paths::locate_cli;
use crate::spec::ExternalAgentSpec;
use crate::terminal::{TerminalHandle, ensure_may_open, spawn_hidden, spawn_visible};
use aai_security::HumanActor;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::time::Duration;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

/// How long the owner has to finish on the vendor's website.
pub const SIGN_IN_LIMIT: Duration = Duration::from_secs(10 * 60);
const STATUS_LIMIT: Duration = Duration::from_secs(20);
const SIGN_OUT_LIMIT: Duration = Duration::from_secs(60);
const EXIT_POLL: Duration = Duration::from_millis(250);

/// How the vendor's program says whether it is signed in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatusProbe {
    /// Claude Code's `auth status`: JSON, exit code 0 when signed in, 1 when not.
    ClaudeJson(&'static [&'static str]),
    /// Exit code 0 when signed in, 1 when not; the output is ignored.
    ExitCode(&'static [&'static str]),
    /// The vendor documents no status command.
    NotDocumented,
}

/// What is fixed about signing in to one vendor's app.
#[derive(Debug, Clone, Copy)]
pub struct SignInProfile {
    /// The preset this belongs to.
    pub agent_id: &'static str,
    /// Plain-text names for the screen: who, which app, whose account.
    pub vendor: &'static str,
    pub app: &'static str,
    pub account: &'static str,
    /// The login command that opens the browser and works without a window.
    pub browser_login: Option<&'static [&'static str]>,
    /// The login command for the vendor's own visible window.
    pub window_login: &'static [&'static str],
    pub logout: Option<&'static [&'static str]>,
    pub status: StatusProbe,
    /// A host the sign-in cannot work without, to tell "offline" apart.
    pub reach: Option<(&'static str, u16)>,
    /// The vendor's own pages; the screen can open these and nothing else.
    pub install_page: &'static str,
    pub terms_page: &'static str,
    /// Where an API key for this vendor comes from, if it has one.
    pub api_key_page: Option<&'static str>,
    /// The documented variables that give a further account folders of its
    /// own, each with the subfolder of the account's folder it gets (empty:
    /// the folder itself). `None` when the vendor documents no way to keep
    /// accounts apart: then there is one account.
    pub account_folders: Option<&'static [(&'static str, &'static str)]>,
}

/// Every vendor whose terms allow this, checked 2026-12-20. Only Claude Code
/// documents a way to keep accounts apart: Antigravity keeps one Google login
/// per computer user, and Copilot CLI switches between its logins itself
/// (`/user`), one in use at a time (checked 2026-12-21).
pub const PROFILES: &[SignInProfile] = &[
    SignInProfile {
        agent_id: "claude-code",
        vendor: "Anthropic",
        app: "Claude Code",
        account: "Claude",
        browser_login: Some(&["auth", "login"]),
        window_login: &["auth", "login"],
        logout: Some(&["auth", "logout"]),
        status: StatusProbe::ClaudeJson(&["auth", "status"]),
        // Every Claude sign-in exchanges its code here (network-config docs).
        reach: Some(("platform.claude.com", 443)),
        install_page: "https://code.claude.com/docs/en/setup",
        terms_page: "https://code.claude.com/docs/en/legal-and-compliance",
        api_key_page: Some("https://platform.claude.com/"),
        // "To stay signed in to multiple accounts at once, such as work and
        // personal accounts, give each account its own configuration
        // directory" (authentication docs, checked 2026-12-21). Claude
        // Console sign-ins without a key are kept in the Anthropic folder,
        // which has its own documented variable (env-vars docs).
        account_folders: Some(&[
            ("CLAUDE_CONFIG_DIR", ""),
            ("ANTHROPIC_CONFIG_DIR", "anthropic"),
        ]),
    },
    SignInProfile {
        agent_id: "antigravity",
        vendor: "Google",
        app: "Antigravity CLI",
        account: "Google",
        browser_login: Some(&["login"]),
        window_login: &["login"],
        logout: Some(&["logout"]),
        status: StatusProbe::ExitCode(&["login", "--status"]),
        reach: Some(("accounts.google.com", 443)),
        install_page: "https://antigravity.google/docs/install/",
        terms_page: "https://antigravity.google/terms/",
        api_key_page: None,
        account_folders: None,
    },
    SignInProfile {
        agent_id: "copilot-cli",
        vendor: "GitHub",
        app: "Copilot CLI",
        account: "GitHub",
        // It may show a one-time code to type on github.com, so its window
        // has to be visible.
        browser_login: None,
        window_login: &["login"],
        // Signing out is only documented inside a session (`/logout`).
        logout: None,
        status: StatusProbe::NotDocumented,
        reach: Some(("github.com", 443)),
        install_page: "https://docs.github.com/en/copilot/how-tos/copilot-cli/set-up-copilot-cli/install-copilot-cli",
        terms_page: "https://docs.github.com/en/site-policy/github-terms/github-terms-for-additional-products-and-features",
        api_key_page: None,
        account_folders: None,
    },
];

pub fn profile_for(agent_id: &str) -> Option<&'static SignInProfile> {
    PROFILES.iter().find(|p| p.agent_id == agent_id)
}

/// Who pays for what the vendor's app does with its current login.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Billing {
    /// The owner's plan, with that plan's limits.
    Plan,
    /// An API key, billed per use.
    ApiKey,
    /// Another provider set up in the vendor's app (a cloud platform).
    OtherProvider,
    /// The app does not say.
    NotReported,
}

/// What the vendor's app says about its login. Nothing here identifies the account.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum AccountState {
    NotInstalled,
    SignedOut,
    SignedIn {
        billing: Billing,
        /// When this login ends at the latest, if the app reports it.
        ends_at: Option<DateTime<Utc>>,
    },
    /// No status command, or an answer that makes no sense.
    Unknown,
}

impl AccountState {
    /// Signed in with the owner's own account rather than an API key.
    fn on_account(&self) -> bool {
        matches!(
            self,
            Self::SignedIn {
                billing: Billing::Plan | Billing::NotReported,
                ..
            }
        )
    }
}

/// `claude auth status`: exit code and the documented fields `authMethod`
/// and `loginExpiresAt`. Other fields (they can name the account) are ignored.
pub fn read_claude_status(exit: &ExitKind, stdout: &str) -> AccountState {
    let fields = match serde_json::from_str::<serde_json::Value>(stdout.trim()) {
        Ok(serde_json::Value::Object(map)) => map,
        // Not the documented answer: never guessed from the exit code alone.
        _ => return AccountState::Unknown,
    };
    match exit {
        ExitKind::Exited(Some(1)) => return AccountState::SignedOut,
        ExitKind::Exited(Some(0)) => {}
        _ => return AccountState::Unknown,
    }
    let text = |name: &str| fields.get(name).and_then(serde_json::Value::as_str);
    let billing = match text("authMethod") {
        Some("none") => return AccountState::SignedOut,
        Some("claude.ai" | "oauth_token") => Billing::Plan,
        Some("api_key" | "api_key_helper") => Billing::ApiKey,
        Some("third_party") => Billing::OtherProvider,
        _ => Billing::NotReported,
    };
    AccountState::SignedIn {
        billing,
        ends_at: text("loginExpiresAt")
            .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
            .map(|d| d.with_timezone(&Utc)),
    }
}

fn read_exit_code(exit: &ExitKind) -> AccountState {
    match exit {
        ExitKind::Exited(Some(0)) => AccountState::SignedIn {
            billing: Billing::NotReported,
            ends_at: None,
        },
        ExitKind::Exited(Some(1)) => AccountState::SignedOut,
        _ => AccountState::Unknown,
    }
}

fn strings(args: &[&str]) -> Vec<String> {
    args.iter().map(|a| (*a).to_string()).collect()
}

fn find(spec: &ExternalAgentSpec) -> ExtResult<PathBuf> {
    locate_cli(&spec.executable, path_var().as_deref(), &process_env)
}

/// Ask the vendor's app whether it is signed in.
pub async fn account_state(
    spec: &ExternalAgentSpec,
    profile: &SignInProfile,
) -> ExtResult<AccountState> {
    let exe = match find(spec) {
        Ok(exe) => exe,
        Err(ExtAgentError::CliMissing { .. }) => return Ok(AccountState::NotInstalled),
        Err(e) => return Err(e),
    };
    let args = match profile.status {
        StatusProbe::ClaudeJson(args) | StatusProbe::ExitCode(args) => args,
        StatusProbe::NotDocumented => return Ok(AccountState::Unknown),
    };
    let plan = probe_plan(spec, exe, &strings(args), STATUS_LIMIT)?;
    let out = launch(&plan, &CancellationToken::new()).await?;
    Ok(match profile.status {
        StatusProbe::ClaudeJson(_) => read_claude_status(&out.exit, &out.stdout),
        _ => read_exit_code(&out.exit),
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SignInVia {
    /// Without a window: the vendor's page opens in the browser.
    Browser,
    /// The vendor's app in its own visible window (it can ask for a code).
    Window,
}

/// Times and places, changed only by tests.
#[derive(Debug, Clone)]
pub struct SignInOptions {
    pub via: SignInVia,
    pub time_limit: Duration,
    /// How often the status is asked while the login command still runs.
    pub status_every: Duration,
    pub reach: Option<(String, u16)>,
    pub reach_limit: Duration,
}

impl SignInOptions {
    pub fn new(profile: &SignInProfile, via: SignInVia) -> Self {
        Self {
            via,
            time_limit: SIGN_IN_LIMIT,
            status_every: Duration::from_secs(8),
            reach: profile.reach.map(|(h, p)| (h.to_string(), p)),
            reach_limit: Duration::from_secs(6),
        }
    }
}

/// How a sign-in ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SignInEnd {
    SignedIn,
    /// The owner pressed Cancel.
    Cancelled,
    /// The emergency stop.
    Stopped,
    TimedOut,
    /// The vendor's sign-in server could not be reached.
    Offline,
    /// The app or its window closed and it is not signed in.
    NotFinished,
    /// It closed, and this app has no way to say whether it is signed in.
    Unconfirmed,
}

/// Ends a running sign-in: `cancel` for the owner, `halt` for the emergency stop.
#[derive(Debug, Clone, Default)]
pub struct SignInControl {
    pub cancel: CancellationToken,
    pub halt: CancellationToken,
}

async fn reachable(spec: &ExternalAgentSpec, opts: &SignInOptions) -> bool {
    let Some((host, port)) = &opts.reach else {
        return true;
    };
    // Behind a proxy a direct connection says nothing; let the app try.
    if spec
        .env_passthrough
        .iter()
        .any(|n| n.eq_ignore_ascii_case("HTTPS_PROXY") || n.eq_ignore_ascii_case("HTTP_PROXY"))
    {
        return true;
    }
    let connect = tokio::net::TcpStream::connect((host.as_str(), *port));
    matches!(
        tokio::time::timeout(opts.reach_limit, connect).await,
        Ok(Ok(_))
    )
}

fn start_login(
    spec: &ExternalAgentSpec,
    profile: &SignInProfile,
    via: SignInVia,
) -> ExtResult<TerminalHandle> {
    let exe = find(spec)?;
    let env = build_env(spec, &process_env, None)?;
    match (via, profile.browser_login) {
        (SignInVia::Browser, Some(args)) => spawn_hidden(&exe, &strings(args), &env, &probe_cwd()),
        _ => spawn_visible(&exe, &strings(profile.window_login), &env, &probe_cwd()),
    }
}

/// Sign in through the vendor's own app and wait, within limits, for it to
/// finish. An account that is signed in already is left as it is.
pub async fn sign_in(
    spec: &ExternalAgentSpec,
    profile: &SignInProfile,
    _owner: &HumanActor,
    emergency_stopped: bool,
    opts: &SignInOptions,
    control: &SignInControl,
) -> ExtResult<SignInEnd> {
    ensure_may_open(emergency_stopped)?;
    spec.validate()?;
    spec.auth
        .ensure_allowed(AuthMode::VendorLogin, &spec.display_name)?;
    if account_state(spec, profile).await?.on_account() {
        return Ok(SignInEnd::SignedIn);
    }
    if !reachable(spec, opts).await {
        return Ok(SignInEnd::Offline);
    }
    if control.halt.is_cancelled() {
        return Ok(SignInEnd::Stopped);
    }
    if control.cancel.is_cancelled() {
        return Ok(SignInEnd::Cancelled);
    }
    let mut login = start_login(spec, profile, opts.via)?;
    let deadline = Instant::now() + opts.time_limit;
    let mut ask_at = Instant::now() + opts.status_every;
    loop {
        tokio::select! {
            biased;
            _ = control.halt.cancelled() => {
                login.terminate();
                return Ok(SignInEnd::Stopped);
            }
            _ = control.cancel.cancelled() => {
                login.close_program();
                return Ok(SignInEnd::Cancelled);
            }
            _ = tokio::time::sleep_until(deadline) => {
                login.close_program();
                return Ok(SignInEnd::TimedOut);
            }
            _ = tokio::time::sleep(EXIT_POLL) => {}
        }
        if login.finished()? {
            break;
        }
        // Some versions stay open after the browser is done. One failed
        // check is not the end of the sign-in; the next one may answer.
        if profile.status != StatusProbe::NotDocumented && Instant::now() >= ask_at {
            match account_state(spec, profile).await {
                Ok(state) if state.on_account() => {
                    login.close_program();
                    return Ok(SignInEnd::SignedIn);
                }
                Ok(_) => {}
                Err(e) => tracing::debug!(error = %e, "status check during a sign-in"),
            }
            ask_at = Instant::now() + opts.status_every;
        }
    }
    Ok(match account_state(spec, profile).await? {
        AccountState::SignedIn { .. } => SignInEnd::SignedIn,
        AccountState::Unknown => SignInEnd::Unconfirmed,
        _ if !reachable(spec, opts).await => SignInEnd::Offline,
        _ => SignInEnd::NotFinished,
    })
}

/// Sign the vendor's app out with its own command. This signs it out for
/// everything on this computer that uses it; the caller has asked the owner.
pub async fn sign_out(
    spec: &ExternalAgentSpec,
    profile: &SignInProfile,
    _owner: &HumanActor,
) -> ExtResult<AccountState> {
    let args = profile.logout.ok_or_else(|| {
        ExtAgentError::AuthNotReady(format!(
            "{} has no documented sign-out command; sign out in the app itself",
            profile.app
        ))
    })?;
    let plan = probe_plan(spec, find(spec)?, &strings(args), SIGN_OUT_LIMIT)?;
    let out = launch(&plan, &CancellationToken::new()).await?;
    if !out.success() {
        // Its output may name the account, so only the exit is reported.
        return Err(ExtAgentError::AuthNotReady(format!(
            "{} could not sign out ({:?})",
            profile.app, out.exit
        )));
    }
    account_state(spec, profile).await
}

#[cfg(test)]
mod tests {
    use super::*;

    const OK: ExitKind = ExitKind::Exited(Some(0));

    fn signed_in(billing: Billing) -> AccountState {
        AccountState::SignedIn {
            billing,
            ends_at: None,
        }
    }

    #[test]
    fn claude_status_uses_the_exit_code_and_documented_fields() {
        let s = read_claude_status(
            &OK,
            r#"{"authMethod":"claude.ai","email":"a@b.c","loginExpiresAt":"2026-12-30T10:00:00.000Z"}"#,
        );
        let AccountState::SignedIn { billing, ends_at } = s else {
            panic!("{s:?}");
        };
        assert_eq!(billing, Billing::Plan);
        assert_eq!(ends_at.unwrap().to_rfc3339(), "2026-12-30T10:00:00+00:00");
        for (method, billing) in [
            ("oauth_token", Billing::Plan),
            ("api_key", Billing::ApiKey),
            ("api_key_helper", Billing::ApiKey),
            ("third_party", Billing::OtherProvider),
            ("something_new", Billing::NotReported),
        ] {
            let json = format!(r#"{{"authMethod":"{method}","loginExpiresAt":null}}"#);
            assert_eq!(read_claude_status(&OK, &json), signed_in(billing));
        }
        assert_eq!(
            read_claude_status(&OK, r#"{"authMethod":"none"}"#),
            AccountState::SignedOut
        );
        assert_eq!(
            read_claude_status(&ExitKind::Exited(Some(1)), r#"{"authMethod":"none"}"#),
            AccountState::SignedOut
        );
    }

    #[test]
    fn strange_claude_status_is_unknown_never_signed_in() {
        for (exit, text) in [
            (OK, ""),
            (OK, "Logged in as someone"),
            (OK, "[1,2]"),
            (ExitKind::Exited(Some(1)), "panic: no such module"),
            (ExitKind::Exited(Some(3)), r#"{"authMethod":"claude.ai"}"#),
            (ExitKind::Exited(None), r#"{"authMethod":"claude.ai"}"#),
            (ExitKind::TimedOut, r#"{"authMethod":"claude.ai"}"#),
        ] {
            assert_eq!(
                read_claude_status(&exit, text),
                AccountState::Unknown,
                "{exit:?} {text}"
            );
        }
        // Odd types in the documented fields are "not reported".
        assert_eq!(
            read_claude_status(&OK, r#"{"authMethod":7,"loginExpiresAt":"soon"}"#),
            signed_in(Billing::NotReported)
        );
    }

    #[test]
    fn every_profile_has_an_allowed_preset_and_https_pages() {
        for p in PROFILES {
            let preset = crate::presets::all()
                .into_iter()
                .find(|s| s.id == p.agent_id)
                .unwrap_or_else(|| panic!("{} has no preset", p.agent_id));
            assert_eq!(preset.auth.mode, AuthMode::VendorLogin);
            assert_eq!(preset.auth.vendor_login, crate::auth::Allowance::Allowed);
            for page in [p.install_page, p.terms_page]
                .into_iter()
                .chain(p.api_key_page)
            {
                assert!(page.starts_with("https://"), "{page}");
            }
            // A long-lived token is never asked for.
            let all = p.browser_login.into_iter().chain([p.window_login]);
            assert!(all.flatten().all(|a| !a.contains("token")));
        }
    }
}
