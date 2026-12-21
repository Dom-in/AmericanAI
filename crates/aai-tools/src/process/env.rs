//! The environment and program lookup for tool processes.

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

/// True for environment variable names that look like they carry a secret.
pub fn is_secret_env_name(name: &str) -> bool {
    const MARKERS: &[&str] = &[
        "KEY",
        "TOKEN",
        "SECRET",
        "PASSWORD",
        "PASSWD",
        "CREDENTIAL",
        "PRIVATE",
        "AUTH",
    ];
    const SUFFIXES: &[&str] = &["DATABASE_URL", "CONNECTION_STRING", "CONNECTIONSTRING"];
    let upper = name.to_uppercase();
    MARKERS.iter().any(|m| upper.contains(m)) || SUFFIXES.iter().any(|s| upper.ends_with(s))
}

/// The parent environment minus anything whose name looks like a secret.
pub fn scrubbed_env() -> Vec<(OsString, OsString)> {
    scrub_env(std::env::vars_os())
}

pub(super) fn scrub_env(
    vars: impl Iterator<Item = (OsString, OsString)>,
) -> Vec<(OsString, OsString)> {
    vars.filter(|(name, _)| !is_secret_env_name(&name.to_string_lossy()))
        .collect()
}

/// Git settings forced on every tool process, as command-line-level config
/// (`GIT_CONFIG_COUNT`/`KEY_n`/`VALUE_n`, git 2.31+), which outranks every
/// config file. `safe.bareRepository=explicit` stops git from treating a
/// directory of plain workspace files (`HEAD`, `config`, `objects/`) as a
/// bare repository, whose `config` could otherwise run programs through
/// `core.fsmonitor`, `diff.external` or textconv drivers during a read-only
/// command. (The real `.git` directory is write-protected by the workspace.)
///
/// The rest keeps the owner's own logins out of an employee's git: no
/// credential helper (Git Credential Manager), no askpass program and no
/// extra HTTP header from the owner's config. Empty values clear each list.
const FORCED_GIT_CONFIG: &[(&str, &str)] = &[
    ("safe.bareRepository", "explicit"),
    ("credential.helper", ""),
    ("core.askPass", ""),
    ("http.extraHeader", ""),
];

/// The environment for tool processes: [`scrubbed_env`] plus
/// [`FORCED_GIT_CONFIG`], appended after any `GIT_CONFIG_*` entries the
/// user already has.
pub fn tool_env() -> Vec<(OsString, OsString)> {
    with_anonymous_ssh(with_forced_git_config(scrubbed_env()))
}

/// The ssh an employee's git runs: as in aai-git's `SSH_COMMAND`, never the
/// owner's keys, ssh-agent or `.ssh/config`, and never a prompt.
const SSH_COMMAND: &str = "ssh -F none -o BatchMode=yes -o IdentitiesOnly=yes \
     -o IdentityAgent=none -o PubkeyAuthentication=no -o PasswordAuthentication=no \
     -o KbdInteractiveAuthentication=no";

pub(super) fn with_anonymous_ssh(mut env: Vec<(OsString, OsString)>) -> Vec<(OsString, OsString)> {
    env.retain(|(k, _)| {
        let k = k.to_string_lossy();
        ![
            "GIT_SSH",
            "GIT_SSH_COMMAND",
            "GIT_SSH_VARIANT",
            "SSH_AUTH_SOCK",
        ]
        .iter()
        .any(|n| k.eq_ignore_ascii_case(n))
    });
    env.push(("GIT_SSH_COMMAND".into(), SSH_COMMAND.into()));
    env.push(("GIT_SSH_VARIANT".into(), "ssh".into()));
    env
}

pub(super) fn with_forced_git_config(
    mut env: Vec<(OsString, OsString)>,
) -> Vec<(OsString, OsString)> {
    let is = |name: &OsString, wanted: &str| name.to_string_lossy().eq_ignore_ascii_case(wanted);
    let existing: usize = env
        .iter()
        .find(|(k, _)| is(k, "GIT_CONFIG_COUNT"))
        .and_then(|(_, v)| v.to_string_lossy().trim().parse().ok())
        .unwrap_or(0);
    env.retain(|(k, _)| !is(k, "GIT_CONFIG_COUNT"));
    for (offset, (key, value)) in FORCED_GIT_CONFIG.iter().enumerate() {
        let n = existing + offset;
        env.retain(|(k, _)| {
            !is(k, &format!("GIT_CONFIG_KEY_{n}")) && !is(k, &format!("GIT_CONFIG_VALUE_{n}"))
        });
        env.push((format!("GIT_CONFIG_KEY_{n}").into(), (*key).into()));
        env.push((format!("GIT_CONFIG_VALUE_{n}").into(), (*value).into()));
    }
    env.push((
        "GIT_CONFIG_COUNT".into(),
        (existing + FORCED_GIT_CONFIG.len()).to_string().into(),
    ));
    env
}

/// Locate a bare program name on `PATH`.
///
/// Only absolute `PATH` entries are searched and never the working directory,
/// so a file planted in the workspace (`cargo.exe`, `git.cmd`) cannot
/// impersonate an allowlisted tool.
pub fn find_program(name: &str) -> Option<PathBuf> {
    find_program_in(name, &std::env::var_os("PATH").unwrap_or_default())
}

pub(super) fn find_program_in(name: &str, path_var: &OsStr) -> Option<PathBuf> {
    if name.is_empty() || name.contains(['/', '\\', ':']) {
        return None;
    }
    let has_extension = Path::new(name).extension().is_some();
    let candidates: Vec<String> = if cfg!(windows) && !has_extension {
        [".exe", ".cmd", ".bat", ".com"]
            .iter()
            .map(|ext| format!("{name}{ext}"))
            .collect()
    } else {
        vec![name.to_string()]
    };
    for dir in std::env::split_paths(path_var) {
        if !dir.is_absolute() {
            continue;
        }
        for candidate in &candidates {
            let full = dir.join(candidate);
            if full.is_file() {
                return Some(full);
            }
        }
    }
    None
}
