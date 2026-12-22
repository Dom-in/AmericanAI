//! Where things may live: the executable, the worktree, the prompt file.

use crate::error::{ExtAgentError, ExtResult};
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

/// Folder inside the worktree for AmericanAI's own files (the prompt). It
/// holds a `.gitignore` of `*`, so it never shows up in the change set.
pub const PRIVATE_DIR: &str = ".aai-extagent";

/// Resolve the spec's executable to an existing file. A bare name is looked
/// up in the absolute entries of `path_var` only (never the current or
/// working directory); an absolute path must exist. Never installs anything.
pub fn resolve_executable(executable: &str, path_var: Option<&OsStr>) -> ExtResult<PathBuf> {
    let missing = |looked_for: String| ExtAgentError::CliMissing {
        name: executable.to_string(),
        looked_for,
    };
    // Every look-up of a vendor's program ends here. A test must not find the
    // owner's own, signed-in one.
    if cfg!(feature = "test-profile") {
        return Err(missing("nothing: this is a test profile".into()));
    }
    let candidate = Path::new(executable);
    if candidate.is_absolute() {
        return if candidate.is_file() {
            Ok(dunce::canonicalize(candidate)
                .map_err(|e| ExtAgentError::io("resolving the executable", e))?)
        } else {
            Err(missing(executable.to_string()))
        };
    }
    if executable.contains(['/', '\\', ':']) {
        return Err(ExtAgentError::InvalidSpec(
            "relative executable paths are not allowed".into(),
        ));
    }
    let names: Vec<String> = if cfg!(windows) && candidate.extension().is_none() {
        [".exe", ".cmd", ".bat", ".com"]
            .iter()
            .map(|ext| format!("{executable}{ext}"))
            .collect()
    } else {
        vec![executable.to_string()]
    };
    if let Some(path_var) = path_var {
        for dir in std::env::split_paths(path_var) {
            if !dir.is_absolute() {
                continue;
            }
            for name in &names {
                let full = dir.join(name);
                if full.is_file() {
                    return Ok(full);
                }
            }
        }
    }
    Err(missing(format!("{} on PATH", names.join(" / "))))
}

/// [`resolve_executable`], and for a known vendor's CLI given by its bare name
/// also the folders its installers document. A CLI installed while this app
/// runs is otherwise not found until the next restart (PATH is read once),
/// and some installers do not change PATH at all.
pub fn locate_cli(
    executable: &str,
    path_var: Option<&OsStr>,
    env: &dyn Fn(&str) -> Option<OsString>,
) -> ExtResult<PathBuf> {
    let on_path = resolve_executable(executable, path_var);
    if !matches!(on_path, Err(ExtAgentError::CliMissing { .. }))
        || Path::new(executable).is_absolute()
        || !crate::argcheck::is_known_vendor(executable)
    {
        return on_path;
    }
    let dirs = std::env::join_paths(install_dirs(env))
        .map_err(|e| ExtAgentError::refused(Path::new(executable), e.to_string()))?;
    // The message of the PATH search is the one worth showing.
    resolve_executable(executable, Some(&dirs)).or(on_path)
}

/// Where the vendors' installers, npm, WinGet and Homebrew put a CLI.
fn install_dirs(env: &dyn Fn(&str) -> Option<OsString>) -> Vec<PathBuf> {
    let under = |var: &str, rest: &[&str]| {
        env(var).map(|base| {
            let mut dir = PathBuf::from(base);
            dir.extend(rest);
            dir
        })
    };
    if cfg!(windows) {
        [
            under("USERPROFILE", &[".local", "bin"]),
            under("APPDATA", &["npm"]),
            under("LOCALAPPDATA", &["Microsoft", "WinGet", "Links"]),
        ]
        .into_iter()
        .flatten()
        .collect()
    } else {
        [
            under("HOME", &[".local", "bin"]),
            under("HOME", &[".claude", "local"]),
            Some("/opt/homebrew/bin".into()),
            Some("/usr/local/bin".into()),
            Some("/usr/bin".into()),
        ]
        .into_iter()
        .flatten()
        .collect()
    }
}

/// An employee's worktree, validated: an existing directory, strictly inside
/// the company's worktree folder, with a `.git` entry (a linked worktree has
/// a `.git` file). Paths are canonical and free of `\\?\` prefixes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Worktree {
    root: PathBuf,
}

impl Worktree {
    pub fn open(path: &Path, allowed_root: &Path) -> ExtResult<Self> {
        let root = dunce::canonicalize(allowed_root)
            .map_err(|e| ExtAgentError::refused(allowed_root, format!("worktree folder: {e}")))?;
        let dir = dunce::canonicalize(path)
            .map_err(|e| ExtAgentError::refused(path, format!("not an existing folder: {e}")))?;
        if !dir.is_dir() {
            return Err(ExtAgentError::refused(&dir, "not a folder"));
        }
        if dir == root || !dir.starts_with(&root) {
            return Err(ExtAgentError::refused(
                &dir,
                format!("outside the company's worktree folder {}", root.display()),
            ));
        }
        if !dir.join(".git").exists() {
            return Err(ExtAgentError::refused(&dir, "not a git worktree (no .git)"));
        }
        Ok(Self { root: dir })
    }

    pub fn path(&self) -> &Path {
        &self.root
    }

    /// Whether `p` (canonicalised if it exists) lies inside the worktree.
    pub fn contains(&self, p: &Path) -> bool {
        let p = dunce::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
        p.starts_with(&self.root)
    }

    /// Create (if needed) and return the private folder, git-ignored.
    pub fn private_dir(&self) -> ExtResult<PathBuf> {
        let dir = self.root.join(PRIVATE_DIR);
        if dir.exists() && !dir.is_dir() {
            return Err(ExtAgentError::refused(&dir, "exists and is not a folder"));
        }
        // A link here could point the prompt file outside the worktree.
        if let Ok(meta) = std::fs::symlink_metadata(&dir)
            && meta.file_type().is_symlink()
        {
            return Err(ExtAgentError::refused(&dir, "is a link"));
        }
        std::fs::create_dir_all(&dir)
            .map_err(|e| ExtAgentError::io("creating the private folder", e))?;
        let ignore = dir.join(".gitignore");
        match std::fs::symlink_metadata(&ignore) {
            Ok(meta) if meta.file_type().is_file() => {}
            Ok(_) => {
                return Err(ExtAgentError::refused(
                    &ignore,
                    "is a link or folder, not a file",
                ));
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                // create_new never follows a link planted in between.
                let mut f = std::fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&ignore)
                    .map_err(|e| ExtAgentError::io("creating the private .gitignore", e))?;
                std::io::Write::write_all(&mut f, b"*\n")
                    .map_err(|e| ExtAgentError::io("writing the private .gitignore", e))?;
            }
            Err(e) => return Err(ExtAgentError::io("checking the private .gitignore", e)),
        }
        Ok(dir)
    }
}

/// Refuse an executable inside the worktree: the agent could plant or
/// replace it between runs.
pub fn ensure_outside_worktree(exe: &Path, worktree: &Worktree) -> ExtResult<()> {
    if worktree.contains(exe) {
        return Err(ExtAgentError::refused(
            exe,
            "the CLI may not be run from inside the worktree",
        ));
    }
    Ok(())
}

/// The prompt, written to a fresh file in the private folder; removed on drop.
pub struct PromptFile {
    path: PathBuf,
}

impl PromptFile {
    pub fn write(worktree: &Worktree, prompt: &str) -> ExtResult<Self> {
        Self::create(
            worktree,
            &format!("prompt-{}.md", uuid::Uuid::now_v7()),
            prompt,
        )
    }

    /// The settings a CLI is started with, kept and removed the same way.
    pub(crate) fn write_settings(worktree: &Worktree, settings: &str) -> ExtResult<Self> {
        Self::create(
            worktree,
            &format!("settings-{}.json", uuid::Uuid::now_v7()),
            settings,
        )
    }

    fn create(worktree: &Worktree, name: &str, text: &str) -> ExtResult<Self> {
        let path = worktree.private_dir()?.join(name);
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .map_err(|e| ExtAgentError::io("creating the prompt file", e))?;
        std::io::Write::write_all(&mut f, text.as_bytes())
            .map_err(|e| ExtAgentError::io("writing the prompt file", e))?;
        Ok(Self { path })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for PromptFile {
    fn drop(&mut self) {
        if let Err(e) = std::fs::remove_file(&self.path) {
            tracing::warn!(path = %self.path.display(), error = %e, "prompt file not removed");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(feature = "test-profile")]
    #[test]
    fn a_test_profile_finds_no_vendor_cli() {
        let home = tempfile::tempdir().unwrap();
        let file = home
            .path()
            .join(format!("claude{}", std::env::consts::EXE_SUFFIX));
        std::fs::write(&file, b"").unwrap();
        for name in ["claude", file.to_str().unwrap()] {
            assert!(matches!(
                locate_cli(name, Some(home.path().as_os_str()), &|_: &str| None),
                Err(ExtAgentError::CliMissing { .. })
            ));
        }
    }

    #[cfg(not(feature = "test-profile"))]
    #[test]
    fn a_vendor_cli_is_found_where_its_installer_put_it() {
        let home = tempfile::tempdir().unwrap();
        let bin = home.path().join(".local").join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        for name in ["claude", "someothertool"] {
            let file = format!("{name}{}", std::env::consts::EXE_SUFFIX);
            std::fs::write(bin.join(file), b"").unwrap();
        }
        let env = |name: &str| {
            matches!(name, "USERPROFILE" | "HOME").then(|| home.path().as_os_str().to_owned())
        };
        let found = locate_cli("claude", None, &env).unwrap();
        assert_eq!(found.parent(), Some(bin.as_path()));
        // Only the vendors' own CLIs are looked for outside PATH.
        assert!(matches!(
            locate_cli("someothertool", None, &env),
            Err(ExtAgentError::CliMissing { .. })
        ));
        // PATH comes first.
        let first = tempfile::tempdir().unwrap();
        let on_path = first
            .path()
            .join(format!("claude{}", std::env::consts::EXE_SUFFIX));
        std::fs::write(&on_path, b"").unwrap();
        let path = first.path().as_os_str();
        assert_eq!(locate_cli("claude", Some(path), &env).unwrap(), on_path);
    }
}
