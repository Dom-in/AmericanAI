//! The environment handed to a server process.
//!
//! A server is third-party code. It gets a minimal environment: the handful
//! of variables a program needs to start, the variables its configuration
//! sets, and nothing that looks like a credential unless the user granted it
//! by name.

use crate::config::EnvInherit;
use std::collections::BTreeMap;

/// Variables a program needs to start and find its runtime, by upper-cased name.
const BASELINE: &[&str] = &[
    // Windows
    "SYSTEMROOT",
    "SYSTEMDRIVE",
    "WINDIR",
    "PATH",
    "PATHEXT",
    "COMSPEC",
    "TEMP",
    "TMP",
    "USERPROFILE",
    "HOMEDRIVE",
    "HOMEPATH",
    "APPDATA",
    "LOCALAPPDATA",
    "PROGRAMDATA",
    "PROGRAMFILES",
    "PROGRAMFILES(X86)",
    "PROGRAMW6432",
    "COMMONPROGRAMFILES",
    "COMMONPROGRAMFILES(X86)",
    "COMMONPROGRAMW6432",
    "ALLUSERSPROFILE",
    "PUBLIC",
    "USERNAME",
    "USERDOMAIN",
    "COMPUTERNAME",
    "NUMBER_OF_PROCESSORS",
    "PROCESSOR_ARCHITECTURE",
    "OS",
    // Unix
    "HOME",
    "USER",
    "LOGNAME",
    "SHELL",
    "LANG",
    "LC_ALL",
    "LC_CTYPE",
    "TERM",
    "TMPDIR",
    "TZ",
];

/// True for variable names that look like they carry a secret.
pub fn is_sensitive_env_name(name: &str) -> bool {
    const MARKERS: &[&str] = &[
        "KEY",
        "TOKEN",
        "SECRET",
        "PASSWORD",
        "PASSWD",
        "PWD_",
        "CREDENTIAL",
        "PRIVATE",
        "AUTH",
        "COOKIE",
        "SESSION",
    ];
    const SUFFIXES: &[&str] = &[
        "DATABASE_URL",
        "CONNECTION_STRING",
        "CONNECTIONSTRING",
        "_DSN",
    ];
    let upper = name.to_uppercase();
    MARKERS.iter().any(|m| upper.contains(m)) || SUFFIXES.iter().any(|s| upper.ends_with(s))
}

fn same_name(a: &str, b: &str) -> bool {
    if cfg!(windows) {
        a.eq_ignore_ascii_case(b)
    } else {
        a == b
    }
}

/// Compute the complete child environment.
///
/// * `parent` is this process's environment;
/// * `passthrough` names parent variables the user explicitly granted (the
///   only way a sensitive-looking parent variable is inherited);
/// * `configured` are the server's own variables, already resolved, which win.
pub fn build_env(
    parent: impl IntoIterator<Item = (String, String)>,
    inherit: EnvInherit,
    passthrough: &[String],
    configured: &BTreeMap<String, String>,
) -> BTreeMap<String, String> {
    let mut env: BTreeMap<String, String> = BTreeMap::new();
    for (name, value) in parent {
        let granted = passthrough.iter().any(|p| same_name(p, &name));
        let inherited = match inherit {
            EnvInherit::Minimal => BASELINE.contains(&name.to_uppercase().as_str()),
            EnvInherit::AllExceptSensitive => !is_sensitive_env_name(&name),
        };
        if granted || inherited {
            env.insert(name, value);
        }
    }
    for (name, value) in configured {
        env.retain(|existing, _| !same_name(existing, name));
        env.insert(name.clone(), value.clone());
    }
    env
}

/// The current process environment as UTF-8 pairs (variables that are not valid Unicode are skipped).
pub fn parent_env() -> Vec<(String, String)> {
    std::env::vars_os()
        .filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?)))
        .collect()
}

/// Look a variable up the way the platform would (case-insensitively on Windows).
pub fn lookup<'a>(env: &'a BTreeMap<String, String>, name: &str) -> Option<&'a str> {
    env.iter()
        .find(|(k, _)| same_name(k, name))
        .map(|(_, v)| v.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parent() -> Vec<(String, String)> {
        [
            ("PATH", "C:\\bin"),
            ("SystemRoot", "C:\\Windows"),
            ("OPENAI_API_KEY", "sk-live"),
            ("GITHUB_TOKEN", "ghp_x"),
            ("AWS_SECRET_ACCESS_KEY", "aws"),
            ("DB_PASSWORD", "pw"),
            ("DATABASE_URL", "postgres://u:p@h/db"),
            ("EDITOR", "vim"),
            ("MY_APP_MODE", "dev"),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
    }

    #[test]
    fn minimal_environment_carries_no_inherited_secrets() {
        let env = build_env(parent(), EnvInherit::Minimal, &[], &BTreeMap::new());
        assert_eq!(env.get("PATH").map(String::as_str), Some("C:\\bin"));
        assert!(env.contains_key("SystemRoot"));
        for name in [
            "OPENAI_API_KEY",
            "GITHUB_TOKEN",
            "AWS_SECRET_ACCESS_KEY",
            "DB_PASSWORD",
            "DATABASE_URL",
            "EDITOR",
            "MY_APP_MODE",
        ] {
            assert!(!env.contains_key(name), "{name} must not be inherited");
        }
    }

    #[test]
    fn wide_inheritance_still_scrubs_secret_looking_names() {
        let env = build_env(
            parent(),
            EnvInherit::AllExceptSensitive,
            &[],
            &BTreeMap::new(),
        );
        assert!(env.contains_key("EDITOR") && env.contains_key("MY_APP_MODE"));
        for name in [
            "OPENAI_API_KEY",
            "GITHUB_TOKEN",
            "AWS_SECRET_ACCESS_KEY",
            "DB_PASSWORD",
            "DATABASE_URL",
        ] {
            assert!(!env.contains_key(name), "{name} must be scrubbed");
        }
    }

    #[test]
    fn only_an_explicit_grant_passes_a_sensitive_variable() {
        let env = build_env(
            parent(),
            EnvInherit::Minimal,
            &["GITHUB_TOKEN".to_string()],
            &BTreeMap::new(),
        );
        assert_eq!(env.get("GITHUB_TOKEN").map(String::as_str), Some("ghp_x"));
        assert!(!env.contains_key("OPENAI_API_KEY"));
    }

    #[test]
    fn configured_variables_are_set_and_override() {
        let configured: BTreeMap<String, String> = [
            ("API_TOKEN".to_string(), "resolved".to_string()),
            ("PATH".to_string(), "D:\\tools".to_string()),
        ]
        .into();
        let env = build_env(parent(), EnvInherit::Minimal, &[], &configured);
        assert_eq!(env["API_TOKEN"], "resolved");
        assert_eq!(lookup(&env, "PATH"), Some("D:\\tools"));
        assert_eq!(
            env.keys()
                .filter(|k| k.eq_ignore_ascii_case("path"))
                .count(),
            1
        );
    }

    #[test]
    fn sensitive_names_are_recognised() {
        for name in [
            "api_key",
            "Token",
            "MY_SECRET",
            "PGPASSWORD",
            "SSH_AUTH_SOCK",
            "SENTRY_DSN",
            "NPM_CONFIG__AUTHTOKEN",
        ] {
            assert!(is_sensitive_env_name(name), "{name}");
        }
        for name in ["PATH", "HOME", "LANG", "NODE_ENV"] {
            assert!(!is_sensitive_env_name(name), "{name}");
        }
    }
}
