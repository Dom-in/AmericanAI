//! The home folder of an employee's shell commands.
//!
//! A command an employee runs must not find the owner's own settings and
//! logins by the usual "~" paths: `~/.ssh`, `~/.gitconfig`, tool logins kept
//! in the home folder. Its `HOME` and `USERPROFILE` point at a folder of the
//! employee's own instead, and git reads no global config. Rust's toolchain
//! stays where it is installed (`CARGO_HOME`, `RUSTUP_HOME`), or builds would
//! stop working.
//!
//! This is not a wall: the command still runs as the owner's Windows user.
//! See [`with_employee_home`].

use std::ffi::OsString;
use std::path::{Path, PathBuf};

#[cfg(windows)]
const NULL_DEVICE: &str = "NUL";
#[cfg(not(windows))]
const NULL_DEVICE: &str = "/dev/null";

/// The folder used as the home of `employee`'s commands, created if needed:
/// `<temp>/americanai-employee-home/<employee>`.
pub fn employee_home(employee: &str) -> std::io::Result<PathBuf> {
    let safe: String = employee
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-')
        .collect();
    if safe.is_empty() {
        return Err(std::io::Error::other(
            "an employee id is needed for its home folder",
        ));
    }
    let home = std::env::temp_dir()
        .join("americanai-employee-home")
        .join(safe);
    std::fs::create_dir_all(&home)?;
    Ok(home)
}

/// `env` with `home` as the home folder. What stays reachable regardless,
/// because the process runs as the owner's user: files under the real
/// profile by their full path, Windows' OpenSSH (which takes the profile from
/// the account, not from `HOME`) and its agent pipe
/// `\\.\pipe\openssh-ssh-agent`. The shell guard refuses ssh programs and
/// git's ssh settings by name; a script that hides them is not caught.
pub fn with_employee_home(
    mut env: Vec<(OsString, OsString)>,
    home: &Path,
) -> Vec<(OsString, OsString)> {
    let is = |k: &OsString, name: &str| k.to_string_lossy().eq_ignore_ascii_case(name);
    let get = |env: &[(OsString, OsString)], name: &str| {
        env.iter()
            .find(|(k, _)| is(k, name))
            .map(|(_, v)| PathBuf::from(v))
    };
    // The toolchain where it is installed, before "~" moves.
    let real_home = get(&env, "USERPROFILE").or_else(|| get(&env, "HOME"));
    for (var, folder) in [("CARGO_HOME", ".cargo"), ("RUSTUP_HOME", ".rustup")] {
        if get(&env, var).is_none()
            && let Some(dir) = real_home.as_ref().map(|h| h.join(folder))
            && dir.is_dir()
        {
            env.push((var.into(), dir.into_os_string()));
        }
    }
    env.retain(|(k, _)| {
        ![
            "HOME",
            "USERPROFILE",
            "HOMEDRIVE",
            "HOMEPATH",
            "GIT_CONFIG_GLOBAL",
        ]
        .iter()
        .any(|n| is(k, n))
    });
    env.push(("HOME".into(), home.into()));
    env.push(("USERPROFILE".into(), home.into()));
    // Not the owner's `~/.gitconfig` (aliases, includes, signing, logins).
    env.push(("GIT_CONFIG_GLOBAL".into(), NULL_DEVICE.into()));
    env
}
