//! The environment a vendor CLI receives: cleared, then an allowlist.
//!
//! The base allowlist is what a Windows program (or a node/python shim) needs
//! to start, plus the profile variables a CLI uses to find *its own* login
//! (USERPROFILE, APPDATA, LOCALAPPDATA, HOME). AmericanAI never looks inside
//! those folders. Everything else, including every API key in the app's own
//! environment, is dropped unless the spec names it, and the spec may not
//! name secret-looking variables.

use crate::auth::AuthMode;
use crate::error::ExtResult;
use crate::spec::ExternalAgentSpec;
use std::ffi::OsString;

#[cfg(windows)]
const BASE: &[&str] = &[
    "PATH",
    "PATHEXT",
    "SYSTEMROOT",
    "SYSTEMDRIVE",
    "WINDIR",
    "COMSPEC",
    "TEMP",
    "TMP",
    "USERPROFILE",
    "USERNAME",
    "HOMEDRIVE",
    "HOMEPATH",
    "APPDATA",
    "LOCALAPPDATA",
    "PROGRAMDATA",
    "PROGRAMFILES",
    "PROGRAMFILES(X86)",
    "COMMONPROGRAMFILES",
    "NUMBER_OF_PROCESSORS",
    "PROCESSOR_ARCHITECTURE",
    "OS",
];

#[cfg(not(windows))]
const BASE: &[&str] = &[
    "PATH",
    "HOME",
    "USER",
    "LANG",
    "LC_ALL",
    "TMPDIR",
    "XDG_CONFIG_HOME",
    "XDG_DATA_HOME",
    "XDG_CACHE_HOME",
    "XDG_STATE_HOME",
];

/// Vendor credentials that are never passed through (MUST_SUPPORT.md rule 4):
/// in subscription mode a stray key would silently replace the owner's
/// login, and nothing of one vendor leaks to another. The spec's own key
/// variable is set only in API-key mode, from the secret store.
pub const VENDOR_KEY_VARS: &[&str] = &[
    "ANTHROPIC_API_KEY",
    "ANTHROPIC_AUTH_TOKEN",
    "CLAUDE_CODE_OAUTH_TOKEN",
    "GEMINI_API_KEY",
    "GOOGLE_API_KEY",
    "META_API_KEY",
    "MISTRAL_API_KEY",
    "DEEPSEEK_API_KEY",
    "OPENAI_API_KEY",
    // GitHub Copilot CLI reads these before its own `copilot login`.
    "COPILOT_GITHUB_TOKEN",
    "GH_TOKEN",
    "GITHUB_TOKEN",
];

/// Set for every run so output parses cleanly.
const FIXED: &[(&str, &str)] = &[("NO_COLOR", "1")];

/// Names copied from the parent environment for this spec.
pub fn allowed_names(spec: &ExternalAgentSpec) -> Vec<&str> {
    BASE.iter()
        .copied()
        .chain(spec.env_passthrough.iter().map(String::as_str))
        .collect()
}

/// Build the child's complete environment.
///
/// `parent` looks a name up in the app's environment (in production
/// `std::env::var_os`, which is case-insensitive on Windows). `api_key` is
/// the key from the secret store, given only when the spec's mode is
/// [`AuthMode::ApiKey`]; it is set under the vendor's documented variable.
///
/// An error for a further account whose own folder is not known: without it
/// the program would run on the app's first account.
pub fn build_env(
    spec: &ExternalAgentSpec,
    parent: &dyn Fn(&str) -> Option<OsString>,
    api_key: Option<&str>,
) -> ExtResult<Vec<(OsString, OsString)>> {
    let mut env: Vec<(OsString, OsString)> = Vec::new();
    for name in allowed_names(spec) {
        if VENDOR_KEY_VARS.iter().any(|v| v.eq_ignore_ascii_case(name)) {
            continue;
        }
        if let Some(value) = parent(name)
            && !env.iter().any(|(k, _)| k.eq_ignore_ascii_case(name))
        {
            env.push((name.into(), value));
        }
    }
    for (k, v) in FIXED {
        env.push(((*k).into(), (*v).into()));
    }
    if spec.auth.mode == AuthMode::ApiKey
        && let (Some(key), Some(cfg)) = (api_key, spec.auth.key.as_ref())
    {
        env.push((cfg.env_var.clone().into(), key.into()));
    }
    for (name, folder) in crate::accounts::folders(spec)? {
        env.retain(|(k, _)| !k.eq_ignore_ascii_case(name));
        env.push((name.into(), folder.into()));
    }
    Ok(env)
}

/// The app's own environment, for [`build_env`].
pub fn process_env(name: &str) -> Option<OsString> {
    std::env::var_os(name)
}
