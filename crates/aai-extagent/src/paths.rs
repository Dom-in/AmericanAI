//! Where things may live: the executable, the worktree, the prompt file.

use crate::error::{ExtAgentError, ExtResult};
use std::ffi::OsStr;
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
        let dir = worktree.private_dir()?;
        let path = dir.join(format!("prompt-{}.md", uuid::Uuid::now_v7()));
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .map_err(|e| ExtAgentError::io("creating the prompt file", e))?;
        std::io::Write::write_all(&mut f, prompt.as_bytes())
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
