//! What differs in a task's folder from the commit it started from. An
//! action run there executes whatever the employee left in it: changed source
//! and tests, but also files that decide what runs without being named
//! (`package.json` scripts, `build.rs`, `conftest.py`) and ignored folders
//! such as `node_modules` or `target` that hold programs. So every difference
//! is listed, each with a hash of its content; the person confirms exactly
//! that list, and the run is refused when the folder no longer matches it.
//!
//! Git is asked with replace refs off (`git replace` cannot make the start
//! commit look like the employee's work), and tracked files git is told to
//! skip (`--skip-worktree`, `--assume-unchanged`) are listed and hashed
//! whether or not they show as changed. Files are compared by content;
//! folders and files over 64 MiB only by name, size and time, which the
//! screen says.

use super::PinnedFile;
use super::hex;
use crate::error::{KitResult, ProjectKitError};
use aai_git::GitCli;
use aai_git::local::{DiffOptions, DiffTarget};

/// Git for looking at a work folder: replace refs are ignored, so they
/// cannot make one commit look like another.
pub fn plain_git() -> GitCli {
    GitCli::new().with_env("GIT_NO_REPLACE_OBJECTS", "1")
}
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::path::Path;

/// Files larger than this are hashed by size and time, not content.
const MAX_HASHED_BYTES: u64 = 64 * 1024 * 1024;
/// Entries of an ignored folder taken into its hash.
const MAX_FOLDER_ENTRIES: usize = 400_000;

/// One difference in a task's folder.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct ChangedFile {
    /// Repository-relative, `/` separated; a folder git ignores ends in `/`.
    pub path: String,
    /// Of the content now; `deleted` when it is gone.
    pub sha256: String,
    /// A file that decides what commands run (see [`is_project_file`]), or
    /// an ignored folder: shown first.
    pub decides_what_runs: bool,
}

impl ChangedFile {
    pub fn pin(&self) -> PinnedFile {
        PinnedFile {
            path: self.path.clone(),
            sha256: self.sha256.clone(),
        }
    }
}

/// File names (compared without case) that tools read to decide what to run.
const NAMES: &[&str] = &[
    // JavaScript and TypeScript
    "package.json",
    ".npmrc",
    ".yarnrc",
    ".yarnrc.yml",
    ".pnpmfile.cjs",
    "pnpm-workspace.yaml",
    "gruntfile.js",
    "gulpfile.js",
    "jsconfig.json",
    ".babelrc",
    "lerna.json",
    "nx.json",
    "turbo.json",
    // Rust
    "build.rs",
    "cargo.toml",
    "rust-toolchain",
    "rust-toolchain.toml",
    // Python
    "conftest.py",
    "setup.py",
    "setup.cfg",
    "pyproject.toml",
    "tox.ini",
    "noxfile.py",
    "pytest.ini",
    "sitecustomize.py",
    "pipfile",
    "requirements.txt",
    // Make, CMake, Bazel, Meson and other task runners
    "makefile",
    "gnumakefile",
    "cmakelists.txt",
    "justfile",
    "taskfile.yml",
    "taskfile.yaml",
    "build",
    "build.bazel",
    "workspace",
    "workspace.bazel",
    "module.bazel",
    ".bazelrc",
    ".bazelversion",
    "meson.build",
    "meson_options.txt",
    "meson.options",
    // Java, Kotlin, .NET, Go, Ruby, PHP, Elixir
    "build.gradle",
    "build.gradle.kts",
    "settings.gradle",
    "settings.gradle.kts",
    "gradle.properties",
    "gradlew",
    "gradlew.bat",
    "pom.xml",
    "global.json",
    "nuget.config",
    "directory.build.props",
    "directory.build.targets",
    "go.mod",
    "go.work",
    "gemfile",
    "rakefile",
    "composer.json",
    "mix.exs",
    // Lock files: they choose the code that is installed and run
    "package-lock.json",
    "npm-shrinkwrap.json",
    "yarn.lock",
    "pnpm-lock.yaml",
    "bun.lockb",
    "cargo.lock",
    "poetry.lock",
    "uv.lock",
    "pipfile.lock",
    "gemfile.lock",
    "composer.lock",
    "go.sum",
    "go.work.sum",
    "gradle.lockfile",
    "mix.lock",
    // Environment read by many tools
    ".env",
];

/// Endings of files that are programs, build configuration or scripts.
const ENDINGS: &[&str] = &[
    ".ps1",
    ".psm1",
    ".sh",
    ".cmd",
    ".bat",
    ".mk",
    ".cmake",
    ".csproj",
    ".fsproj",
    ".vbproj",
    ".props",
    ".targets",
    ".gemspec",
    ".bzl",
    ".bazel",
    ".gradle",
    ".gradle.kts",
];

/// Name starts of configuration files (`.eslintrc.json`, `tsconfig.base.json`).
const STARTS: &[&str] = &[
    ".eslintrc",
    "tsconfig",
    ".env.",
    ".pnp.",
    ".mocharc",
    ".swcrc",
];

/// Folders whose files configure a tool or the build.
const FOLDERS: &[&str] = &[
    ".cargo/",
    ".mvn/",
    ".husky/",
    ".config/",
    "gradle/",
    "buildsrc/",
    ".yarn/",
    ".vscode/",
    ".devcontainer/",
    ".github/",
];

/// Whether `path` (repository-relative, `/` separated) is a file that can
/// change what a command runs without being named in it.
pub fn is_project_file(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    let name = lower.rsplit('/').next().unwrap_or(&lower);
    let parts: Vec<&str> = name.split('.').collect();
    NAMES.contains(&name)
        || ENDINGS.iter().any(|e| name.ends_with(e))
        || STARTS.iter().any(|s| name.starts_with(s))
        // vite.config.ts, eslint.config.mjs, karma.conf.js, jest.config.json
        || parts.len() >= 3 && matches!(parts[parts.len() - 2], "config" | "conf")
        || FOLDERS
            .iter()
            .any(|f| lower.starts_with(f) || lower.contains(&format!("/{f}")))
}

/// Every difference in `folder` from where its branch left `upstream` (the
/// repository's own checkout): tracked files changed, added, removed or
/// renamed, in commits or not; new files; and everything git ignores, a
/// whole ignored folder as one entry. Files that decide what runs first.
pub async fn folder_changes(folder: &Path, upstream: &str) -> KitResult<Vec<ChangedFile>> {
    let repo = plain_git().at(folder);
    let head = repo.head_commit().await?;
    let base = repo
        .merge_base(upstream, &head)
        .await?
        .unwrap_or_else(|| upstream.to_string());
    let diff = repo
        .diff(
            &DiffTarget::Against(base),
            &DiffOptions {
                // Only the file list is used.
                max_patch_bytes: 1,
                context_lines: 0,
                ..DiffOptions::default()
            },
        )
        .await?;
    let status = repo.status().await?;
    let ignored = repo.ignored().await?;
    let masked = repo.masked().await?;

    let mut paths: BTreeSet<String> = diff
        .stat
        .into_iter()
        .flat_map(|s| std::iter::once(s.path).chain(s.old_path))
        .collect();
    paths.extend(status.untracked().into_iter().map(str::to_string));
    paths.extend(ignored);
    paths.extend(masked);

    let root = folder.to_path_buf();
    let mut out = tokio::task::spawn_blocking(move || -> std::io::Result<Vec<ChangedFile>> {
        paths
            .into_iter()
            .map(|path| {
                let sha256 = content_hash(&root.join(path.trim_end_matches('/')))?;
                Ok(ChangedFile {
                    decides_what_runs: path.ends_with('/') || is_project_file(&path),
                    path,
                    sha256,
                })
            })
            .collect()
    })
    .await
    .map_err(|e| io(folder, e.to_string()))?
    .map_err(|e| io(folder, e.to_string()))?;
    out.sort_by(|a, b| (!a.decides_what_runs, &a.path).cmp(&(!b.decides_what_runs, &b.path)));
    Ok(out)
}

fn io(path: &Path, message: String) -> ProjectKitError {
    ProjectKitError::Io {
        path: path.to_path_buf(),
        message,
    }
}

/// Hash of what is at `path` now: a file's content, a folder's tree.
fn content_hash(path: &Path) -> std::io::Result<String> {
    let meta = match std::fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok("deleted".into()),
        Err(e) => return Err(e),
    };
    let mut h = Sha256::new();
    if meta.is_dir() {
        folder_hash(path, &mut h)?;
    } else {
        entry_hash(path, &meta, &mut h)?;
    }
    Ok(hex(&h.finalize()))
}

fn modified_nanos(meta: &std::fs::Metadata) -> std::io::Result<u128> {
    Ok(meta
        .modified()?
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos())
}

fn entry_hash(path: &Path, meta: &std::fs::Metadata, h: &mut Sha256) -> std::io::Result<()> {
    if meta.file_type().is_symlink() {
        h.update(b"link\0");
        h.update(std::fs::read_link(path)?.to_string_lossy().as_bytes());
    } else if meta.len() > MAX_HASHED_BYTES {
        h.update(b"large\0");
        h.update(meta.len().to_le_bytes());
        h.update(modified_nanos(meta)?.to_le_bytes());
    } else {
        h.update(b"file\0");
        h.update(Sha256::digest(std::fs::read(path)?));
    }
    Ok(())
}

/// A folder's tree: names, sizes and modification times of everything in
/// it (contents are not read: `node_modules` and `target` are large). A
/// change to any file changes its time, so the hash changes too.
fn folder_hash(root: &Path, h: &mut Sha256) -> std::io::Result<()> {
    let mut stack = vec![root.to_path_buf()];
    let mut seen = 0usize;
    while let Some(dir) = stack.pop() {
        let mut entries: Vec<_> = std::fs::read_dir(&dir)?.collect::<Result<_, _>>()?;
        entries.sort_by_key(std::fs::DirEntry::file_name);
        for e in entries {
            seen += 1;
            if seen > MAX_FOLDER_ENTRIES {
                // Too large to compare: the hash then differs every time, so
                // the person is asked again rather than told it is the same.
                h.update(b"too-large\0");
                h.update(
                    std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .unwrap_or_default()
                        .as_nanos()
                        .to_le_bytes(),
                );
                return Ok(());
            }
            let path = e.path();
            let meta = std::fs::symlink_metadata(&path)?;
            let rel = path.strip_prefix(root).unwrap_or(&path);
            h.update(rel.to_string_lossy().as_bytes());
            h.update([0]);
            if meta.is_dir() {
                h.update(b"dir");
                stack.push(path);
            } else if meta.file_type().is_symlink() {
                h.update(b"link\0");
                h.update(std::fs::read_link(&path)?.to_string_lossy().as_bytes());
            } else {
                h.update(meta.len().to_le_bytes());
                h.update(modified_nanos(&meta)?.to_le_bytes());
            }
            h.update([0]);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::is_project_file;

    #[test]
    fn files_that_decide_what_runs_are_recognised() {
        for p in [
            "package.json",
            "web/package.json",
            "build.rs",
            "crates/x/build.rs",
            "Cargo.toml",
            "Cargo.lock",
            "tests/conftest.py",
            "Makefile",
            "scripts/setup.ps1",
            "vite.config.ts",
            "apps/desktop/vitest.config.mts",
            "eslint.config.js",
            "karma.conf.js",
            ".eslintrc.json",
            "tsconfig.json",
            "tsconfig.base.json",
            "gradle/wrapper/gradle-wrapper.properties",
            "buildSrc/src/main/kotlin/x.kt",
            "go.work",
            "Pipfile",
            "BUILD.bazel",
            "tools/defs.bzl",
            "meson.build",
            "pnpm-lock.yaml",
            "yarn.lock",
            ".cargo/config.toml",
            "sub/.cargo/config.toml",
            ".env.local",
            ".pnp.cjs",
            "App.csproj",
        ] {
            assert!(is_project_file(p), "{p}");
        }
        for p in [
            "src/main.rs",
            "src/filter.test.ts",
            "README.md",
            "config.ts",
            "src/config/index.ts",
        ] {
            assert!(!is_project_file(p), "{p}");
        }
    }
}
