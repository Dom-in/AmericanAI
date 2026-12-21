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

/// The folder used as the home of `employee`'s commands, created if needed.
///
/// Windows: `%TEMP%\\americanai-employee-home\\<employee>`; the user's temp
/// folder is private to the user. Elsewhere `/tmp` is shared, so the folder is
/// `$XDG_DATA_HOME` (or `~/.local/share`)`/americanai/employee-home/<employee>`,
/// made `0700` and checked before use: a real folder, not a link, owned by
/// this user, with no access for others.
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
    let home = homes_root()?.join(safe);
    std::fs::create_dir_all(&home)?;
    private(&home)?;
    Ok(home)
}

#[cfg(windows)]
fn homes_root() -> std::io::Result<PathBuf> {
    Ok(std::env::temp_dir().join("americanai-employee-home"))
}

#[cfg(not(windows))]
fn homes_root() -> std::io::Result<PathBuf> {
    let data = std::env::var_os("XDG_DATA_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| {
            std::env::var_os("HOME")
                .filter(|v| !v.is_empty())
                .map(|h| PathBuf::from(h).join(".local/share"))
        })
        .ok_or_else(|| std::io::Error::other("neither XDG_DATA_HOME nor HOME is set"))?;
    let root = data.join("americanai").join("employee-home");
    std::fs::create_dir_all(&root)?;
    private(&root)?;
    Ok(root)
}

#[cfg(windows)]
fn private(_dir: &Path) -> std::io::Result<()> {
    Ok(())
}

/// `0700`, then check: a folder (not a link), this user's, closed to others.
#[cfg(not(windows))]
fn private(dir: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    let meta = std::fs::symlink_metadata(dir)?;
    if !meta.file_type().is_dir() {
        return Err(std::io::Error::other(format!(
            "{} is not a plain folder",
            dir.display()
        )));
    }
    // Only the owner may change the mode: this fails for someone else's folder.
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    let meta = std::fs::symlink_metadata(dir)?;
    // The user's own home folder tells whose this process is.
    let mine = std::env::var_os("HOME")
        .and_then(|h| std::fs::metadata(h).ok())
        .is_some_and(|h| h.uid() == meta.uid());
    if !mine || meta.mode() & 0o077 != 0 {
        return Err(std::io::Error::other(format!(
            "{} is not private to this user",
            dir.display()
        )));
    }
    Ok(())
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
