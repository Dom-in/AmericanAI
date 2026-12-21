//! Files that decide what a command runs without being named in it: an
//! approved `npm test` runs the scripts in `package.json`, `cargo test` runs
//! `build.rs`, `pytest` loads every `conftest.py`. In a task's folder the
//! employee may have changed them, so the owner is asked before an action
//! runs there with such changes.
//!
//! The list is a careful guess, not a promise: a test can run any file.

use crate::error::KitResult;
use aai_git::GitCli;
use aai_git::local::{DiffOptions, DiffTarget};
use std::collections::BTreeSet;
use std::path::Path;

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
    // Make, CMake and other task runners
    "makefile",
    "gnumakefile",
    "cmakelists.txt",
    "justfile",
    "taskfile.yml",
    "taskfile.yaml",
    // Java, Kotlin, .NET, Go, Ruby, PHP, Elixir
    "build.gradle",
    "build.gradle.kts",
    "settings.gradle",
    "settings.gradle.kts",
    "gradlew",
    "gradlew.bat",
    "gradle-wrapper.properties",
    "pom.xml",
    "global.json",
    "nuget.config",
    "directory.build.props",
    "directory.build.targets",
    "go.mod",
    "gemfile",
    "rakefile",
    "composer.json",
    "mix.exs",
    // Environment read by many tools
    ".env",
];

/// Endings of files that are programs, build configuration or scripts.
const ENDINGS: &[&str] = &[
    ".ps1", ".psm1", ".sh", ".cmd", ".bat", ".mk", ".cmake", ".csproj", ".fsproj", ".vbproj",
    ".props", ".targets", ".gemspec",
];

/// Folders whose files configure a tool.
const FOLDERS: &[&str] = &[".cargo/", ".mvn/", ".husky/", ".config/"];

/// Whether `path` (repository-relative, `/` separated) is a file that can
/// change what a command runs without being named in it.
pub fn is_project_file(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    let name = lower.rsplit('/').next().unwrap_or(&lower);
    NAMES.contains(&name)
        || ENDINGS.iter().any(|e| name.ends_with(e))
        // vite.config.ts, jest.config.js, eslint.config.mjs and the like
        || name.split('.').count() >= 3
            && name.split('.').rev().nth(1) == Some("config")
            && [".js", ".cjs", ".mjs", ".ts", ".cts", ".mts"]
                .iter()
                .any(|e| name.ends_with(e))
        || name.starts_with(".env.")
        || FOLDERS
            .iter()
            .any(|f| lower.starts_with(f) || lower.contains(&format!("/{f}")))
}

/// Project files that differ in `folder` from commit `base` (changed,
/// added, removed or new and not ignored), sorted.
pub async fn changed_project_files(folder: &Path, base: &str) -> KitResult<Vec<String>> {
    let repo = GitCli::new().at(folder);
    let diff = repo
        .diff(
            &DiffTarget::Against(base.to_string()),
            &DiffOptions {
                // Only the file list is used.
                max_patch_bytes: 1,
                context_lines: 0,
                ..DiffOptions::default()
            },
        )
        .await?;
    let status = repo.status().await?;
    let mut out: BTreeSet<String> = diff
        .stat
        .into_iter()
        .flat_map(|s| std::iter::once(s.path).chain(s.old_path))
        .collect();
    out.extend(status.untracked().into_iter().map(str::to_string));
    out.retain(|p| is_project_file(p));
    Ok(out.into_iter().collect())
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
            "tests/conftest.py",
            "Makefile",
            "scripts/setup.ps1",
            "vite.config.ts",
            "apps/desktop/vitest.config.mts",
            ".cargo/config.toml",
            "sub/.cargo/config.toml",
            ".env.local",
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
            "pnpm-lock.yaml",
        ] {
            assert!(!is_project_file(p), "{p}");
        }
    }
}
