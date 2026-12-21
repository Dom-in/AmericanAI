//! What differs in a task's folder from a commit. An action run there
//! executes whatever the employee left in it: changed source and tests, but
//! also files that decide what runs without being named (`package.json`
//! scripts, `build.rs`, `conftest.py`) and untracked folders such as
//! `node_modules` or `target` that hold programs. So every difference is
//! listed, each with a hash of its content; the person confirms exactly that
//! list, and the run is refused when the folder no longer matches it.
//!
//! Git is not asked what changed in the folder: its index, stat cache,
//! skip flags, attributes, filters and worktree settings can all be set from
//! inside the folder. Git only lists the commit's tree, from the
//! repository's own `.git` folder named outright, with replace refs off. The
//! folder itself (the path the app recorded) is walked and every file's raw
//! bytes are compared with the stored blob; only a change of line endings
//! alone (CRLF and LF) counts as the same. Folders that hold no tracked file
//! are one entry each, compared by the names, sizes and times of what is in
//! them, as are files over 64 MiB; the screen says so.
//!
//! This guards against git tricks played from inside the folder. It does not
//! guard against a program running as the same Windows user that rewrites
//! the app's own files (its database, the clone's object store): that user
//! can change anything the app can.

use super::PinnedFile;
use super::hex;
use crate::error::{KitResult, ProjectKitError};
use aai_git::GitCli;
use aai_git::local::{Repo, TreeEntry};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// Git on the repository's own objects: its `.git` folder named outright,
/// so nothing in a work folder (a `.git` file, `core.worktree`) can point it
/// elsewhere, and replace refs off, so one commit cannot pose as another.
pub fn objects_git(clone: &Path) -> KitResult<Repo> {
    let git_dir = clone.join(".git");
    if !git_dir.is_dir() {
        return Err(ProjectKitError::Invalid(format!(
            "{} is not a plain git checkout (no .git folder)",
            clone.display()
        )));
    }
    Ok(GitCli::new()
        .with_env("GIT_DIR", &git_dir)
        .with_env("GIT_NO_REPLACE_OBJECTS", "1")
        .at(clone))
}

/// The commit `rev` (`HEAD`, `refs/heads/...`) names in the repository.
pub async fn commit_of(clone: &Path, rev: &str) -> KitResult<String> {
    Ok(objects_git(clone)?.rev_parse(rev).await?)
}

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
    /// The path is in the commit (changed or deleted), not new.
    #[serde(skip)]
    pub in_commit: bool,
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

/// Every difference in `folder` from `commit` of the repository at
/// `clone`: tracked files changed, added or removed, and every file or
/// folder that is not in the commit. Files that decide what runs first.
pub async fn folder_changes(
    clone: &Path,
    folder: &Path,
    commit: &str,
) -> KitResult<Vec<ChangedFile>> {
    let tree = objects_git(clone)?.ls_tree(commit).await?;
    let (root, repo) = (folder.to_path_buf(), clone.to_path_buf());
    let mut out = tokio::task::spawn_blocking(move || compare(&root, &repo, tree))
        .await
        .map_err(|e| io(folder, e.to_string()))?
        .map_err(|e| io(folder, e.to_string()))?;
    out.sort_by(|a, b| (!a.decides_what_runs, &a.path).cmp(&(!b.decides_what_runs, &b.path)));
    Ok(out)
}

/// Walk `root` against the commit's tree.
fn compare(root: &Path, clone: &Path, tree: Vec<TreeEntry>) -> std::io::Result<Vec<ChangedFile>> {
    let tracked: BTreeMap<String, TreeEntry> =
        tree.into_iter().map(|e| (e.path.clone(), e)).collect();
    let mut dirs: BTreeSet<String> = BTreeSet::new();
    for path in tracked.keys() {
        let mut at = path.as_str();
        while let Some((parent, _)) = at.rsplit_once('/') {
            dirs.insert(parent.to_string());
            at = parent;
        }
    }
    let mut seen: BTreeSet<String> = BTreeSet::new();
    let mut out = Vec::new();
    let mut stack: Vec<(PathBuf, String)> = vec![(root.to_path_buf(), String::new())];
    while let Some((dir, prefix)) = stack.pop() {
        for e in std::fs::read_dir(&dir)? {
            let e = e?;
            let name = e.file_name().to_string_lossy().into_owned();
            // The folder's own link to git is not part of the project, but
            // one pointing anywhere else is listed: git run by the action
            // would work on another repository.
            if prefix.is_empty() && name == ".git" {
                if !own_git_link(&e.path(), clone) {
                    out.push(changed(".git".into(), content_hash(&e.path())?, false));
                }
                continue;
            }
            let rel = format!("{prefix}{name}");
            let path = e.path();
            let meta = std::fs::symlink_metadata(&path)?;
            let entry = tracked.get(&rel);
            if meta.is_dir() && entry.is_none() {
                if dirs.contains(&rel) {
                    stack.push((path, format!("{rel}/")));
                } else {
                    // Holds no tracked file: one entry for all of it.
                    out.push(changed(format!("{rel}/"), content_hash(&path)?, false));
                }
                continue;
            }
            if let Some(t) = entry {
                seen.insert(rel.clone());
                if same_as_stored(&path, &meta, t)? {
                    continue;
                }
            }
            let suffix = if meta.is_dir() { "/" } else { "" };
            let mut c = changed(
                format!("{rel}{suffix}"),
                content_hash(&path)?,
                entry.is_some(),
            );
            // A link (or a Windows junction) can lead anywhere.
            c.decides_what_runs |= meta.file_type().is_symlink();
            out.push(c);
        }
    }
    for path in tracked.keys() {
        if !seen.contains(path) {
            out.push(changed(path.clone(), "deleted".into(), true));
        }
    }
    Ok(out)
}

/// The code in a work folder at one moment, whatever is committed of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodeState {
    /// The folder's `HEAD`.
    pub commit: String,
    /// Digest of every file git does not ignore (names and contents). It
    /// stays the same when those files are committed as they are, and when
    /// build output or installed packages change.
    pub digest: String,
    /// A file differs from `commit`, is new or is gone.
    pub uncommitted: bool,
}

/// Read the code in `folder`, a checkout or work folder of the repository at
/// `clone`. File contents are read, never git's cached view of them; git says
/// only which files it ignores, and a file `HEAD` holds always counts.
pub async fn code_state(clone: &Path, folder: &Path) -> KitResult<CodeState> {
    if !own_git_link(&folder.join(".git"), clone) {
        return Err(ProjectKitError::Invalid(format!(
            "{} is not a work folder of this repository",
            folder.display()
        )));
    }
    let here = GitCli::new().at(folder);
    let commit = here.head_commit().await?;
    let ignored: BTreeSet<String> = here
        .ignored()
        .await?
        .into_iter()
        .map(|p| p.trim_end_matches('/').to_string())
        .collect();
    let tree = objects_git(clone)?.ls_tree(&commit).await?;
    let root = folder.to_path_buf();
    let (digest, uncommitted) =
        tokio::task::spawn_blocking(move || read_code(&root, &tree, &ignored))
            .await
            .map_err(|e| io(folder, e.to_string()))?
            .map_err(|e| io(folder, e.to_string()))?;
    Ok(CodeState {
        commit,
        digest,
        uncommitted,
    })
}

fn read_code(
    root: &Path,
    tree: &[TreeEntry],
    ignored: &BTreeSet<String>,
) -> std::io::Result<(String, bool)> {
    let tracked: BTreeMap<&str, &TreeEntry> = tree.iter().map(|e| (e.path.as_str(), e)).collect();
    let holds_tracked = |dir: &str| {
        let prefix = format!("{dir}/");
        tracked
            .range(prefix.as_str()..)
            .next()
            .is_some_and(|(p, _)| p.starts_with(&prefix))
    };
    let mut files: BTreeMap<String, String> = BTreeMap::new();
    let (mut same, mut uncommitted) = (0, false);
    let mut stack = vec![(root.to_path_buf(), String::new())];
    while let Some((dir, prefix)) = stack.pop() {
        for e in std::fs::read_dir(&dir)? {
            let e = e?;
            let name = e.file_name().to_string_lossy().into_owned();
            if name == ".git" {
                continue;
            }
            let rel = format!("{prefix}{name}");
            let path = e.path();
            let meta = std::fs::symlink_metadata(&path)?;
            let entry = tracked.get(rel.as_str());
            if entry.is_none() && ignored.contains(&rel) && !holds_tracked(&rel) {
                continue;
            }
            if meta.is_dir() {
                stack.push((path, format!("{rel}/")));
                continue;
            }
            match entry {
                Some(t) if same_as_stored(&path, &meta, t)? => same += 1,
                _ => uncommitted = true,
            }
            files.insert(rel, content_hash(&path)?);
        }
    }
    let mut h = Sha256::new();
    for (path, hash) in &files {
        h.update((path.len() as u64).to_le_bytes());
        h.update(path.as_bytes());
        h.update(hash.as_bytes());
    }
    // A submodule is a folder here, not a file that could be missing.
    let expected = tree.iter().filter(|t| t.kind == "blob").count();
    Ok((hex(&h.finalize()), uncommitted || same < expected))
}

/// Whether `link` (a folder's `.git`) is the repository's own `.git`
/// folder, or a worktree link into it as `git worktree add` writes one.
fn own_git_link(link: &Path, clone: &Path) -> bool {
    let canon = |p: &Path| std::fs::canonicalize(p).ok();
    let Ok(meta) = std::fs::symlink_metadata(link) else {
        return false;
    };
    if meta.is_dir() {
        return canon(link).is_some() && canon(link) == canon(&clone.join(".git"));
    }
    if !meta.is_file() {
        return false;
    }
    let Ok(text) = std::fs::read_to_string(link) else {
        return false;
    };
    let Some(target) = text.trim_end().strip_prefix("gitdir: ") else {
        return false;
    };
    if text.trim_end().contains('\n') {
        return false;
    }
    let target = match Path::new(target) {
        t if t.is_absolute() => t.to_path_buf(),
        t => link.parent().unwrap_or(link).join(t),
    };
    let (Some(target), Some(worktrees)) = (canon(&target), canon(&clone.join(".git/worktrees")))
    else {
        return false;
    };
    target.parent() == Some(worktrees.as_path())
}

fn changed(path: String, sha256: String, in_commit: bool) -> ChangedFile {
    ChangedFile {
        decides_what_runs: path.ends_with('/') || path == ".git" || is_project_file(&path),
        path,
        sha256,
        in_commit,
    }
}

/// Whether the file at `path` holds what the tree stores, byte for byte or
/// differing only in CRLF line endings.
fn same_as_stored(
    path: &Path,
    meta: &std::fs::Metadata,
    stored: &TreeEntry,
) -> std::io::Result<bool> {
    let bytes = match stored.mode.as_str() {
        "100644" | "100755" if meta.is_file() && meta.len() <= MAX_HASHED_BYTES => {
            std::fs::read(path)?
        }
        "120000" if meta.file_type().is_symlink() => std::fs::read_link(path)?
            .to_string_lossy()
            .replace('\\', "/")
            .into_bytes(),
        // A submodule, a large file, or a different kind of entry now.
        _ => return Ok(false),
    };
    // The executable bit, where there is one, is part of what is stored.
    if meta.is_file()
        && let Some(exec) = is_executable(meta)
        && exec != (stored.mode == "100755")
    {
        return Ok(false);
    }
    if blob_id(&bytes, &stored.id) == stored.id {
        return Ok(true);
    }
    if !bytes.contains(&b'\r') {
        return Ok(false);
    }
    let mut lf = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\r' && bytes.get(i + 1) == Some(&b'\n') {
            i += 1;
            continue;
        }
        lf.push(bytes[i]);
        i += 1;
    }
    Ok(blob_id(&lf, &stored.id) == stored.id)
}

/// Git's id of a blob holding `bytes`, in the hash the repository uses
/// (SHA-1, or SHA-256 when `like` is 64 characters long).
fn blob_id(bytes: &[u8], like: &str) -> String {
    let header = format!("blob {}\0", bytes.len());
    if like.len() == 64 {
        let mut h = Sha256::new();
        h.update(header.as_bytes());
        h.update(bytes);
        hex(&h.finalize())
    } else {
        use sha1::Digest as _;
        let mut h = sha1::Sha1::new();
        h.update(header.as_bytes());
        h.update(bytes);
        hex(&h.finalize())
    }
}

/// Whether a file may be run as a program; `None` where the file system
/// has no such bit (Windows).
fn is_executable(meta: &std::fs::Metadata) -> Option<bool> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        Some(meta.permissions().mode() & 0o111 != 0)
    }
    #[cfg(not(unix))]
    {
        let _ = meta;
        None
    }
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
        if is_executable(meta) == Some(true) {
            h.update(b"exec\0");
        }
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
