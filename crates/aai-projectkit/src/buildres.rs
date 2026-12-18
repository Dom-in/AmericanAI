//! Build resources for huge workspaces: one shared cargo output folder per
//! repository (instead of a multi-GB `target/` in every agent worktree), a
//! per-repository limit on concurrent builds, a free-disk-space guard, and
//! keeping the plan's test flags (`--test-threads=1`) on test commands.

use crate::error::{KitResult, ProjectKitError};
use crate::plan::{BuildEnv, CheckStep, StepKind};
use aai_git::RepositoryId;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

pub const DEFAULT_MAX_PARALLEL_BUILDS: u32 = 1;
pub const MAX_PARALLEL_BUILDS: u32 = 16;
pub const DEFAULT_MIN_FREE_DISK_GB: u32 = 15;
const GB: u64 = 1024 * 1024 * 1024;

/// Owner settings per repository.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BuildSettings {
    /// Shared build output folder for every worktree of the repository (for
    /// example on another drive). `None`: each worktree builds into its own `target/`.
    pub target_dir: Option<PathBuf>,
    /// At most this many builds/tests of the repository run at once.
    pub max_parallel_builds: u32,
    /// Refuse to start a build with less free space than this.
    pub min_free_disk_gb: u32,
}

impl Default for BuildSettings {
    fn default() -> Self {
        Self {
            target_dir: None,
            max_parallel_builds: DEFAULT_MAX_PARALLEL_BUILDS,
            min_free_disk_gb: DEFAULT_MIN_FREE_DISK_GB,
        }
    }
}

impl BuildSettings {
    pub fn validate(&self) -> KitResult<()> {
        if !(1..=MAX_PARALLEL_BUILDS).contains(&self.max_parallel_builds) {
            return Err(ProjectKitError::Invalid(format!(
                "parallel builds must be between 1 and {MAX_PARALLEL_BUILDS}"
            )));
        }
        if self.min_free_disk_gb > 4096 {
            return Err(ProjectKitError::Invalid(
                "the free-space threshold is at most 4096 GB".into(),
            ));
        }
        if let Some(dir) = &self.target_dir
            && (!dir.is_absolute() || dir.parent().is_none())
        {
            return Err(ProjectKitError::Invalid(format!(
                "the build folder {} must be a full path below a drive's root",
                dir.display()
            )));
        }
        Ok(())
    }

    pub fn build_env(&self) -> BuildEnv {
        BuildEnv {
            cargo_target_dir: self.target_dir.clone(),
        }
    }
}

/// Free space where a build writes. Injectable for tests.
pub trait DiskSpace: Send + Sync {
    fn available_bytes(&self, path: &Path) -> KitResult<u64>;
}

/// Reads free space from the operating system (the disk holding `path`).
pub struct SystemDiskSpace;

impl DiskSpace for SystemDiskSpace {
    fn available_bytes(&self, path: &Path) -> KitResult<u64> {
        // The longest mount point that contains the path is its disk.
        let probe = existing_ancestor(path);
        let canonical =
            std::fs::canonicalize(&probe).map_err(|e| crate::source::io_err(&probe, e))?;
        let key = normalise(&canonical);
        let disks = sysinfo::Disks::new_with_refreshed_list().map_err(|e| {
            ProjectKitError::Invalid(format!("the list of disks could not be read: {e}"))
        })?;
        disks
            .iter()
            .filter(|d| key.starts_with(&normalise(d.mount_point())))
            .max_by_key(|d| d.mount_point().as_os_str().len())
            .map(|d| d.available_space())
            .ok_or_else(|| {
                ProjectKitError::NotFound(format!("the disk holding {}", path.display()))
            })
    }
}

fn existing_ancestor(path: &Path) -> PathBuf {
    let mut p = path.to_path_buf();
    while !p.exists() {
        match p.parent() {
            Some(parent) => p = parent.to_path_buf(),
            None => break,
        }
    }
    p
}

fn normalise(p: &Path) -> String {
    let s = p.to_string_lossy().replace('\\', "/");
    let s = s.strip_prefix("//?/").unwrap_or(&s).to_string();
    if cfg!(windows) { s.to_lowercase() } else { s }
}

/// Refuse with a clear message when `path`'s disk has less than `min_gb` free.
/// Returns the free bytes otherwise.
pub fn check_free_space(disk: &dyn DiskSpace, path: &Path, min_gb: u32) -> KitResult<u64> {
    let free = disk.available_bytes(path)?;
    if free < u64::from(min_gb) * GB {
        return Err(ProjectKitError::LowDisk {
            path: path.to_path_buf(),
            free_gb: free as f64 / GB as f64,
            need_gb: min_gb,
        });
    }
    Ok(free)
}

/// Whether a step compiles or tests code (and so needs a build slot).
pub fn needs_build_slot(step: &CheckStep) -> bool {
    matches!(step.kind, StepKind::Build | StepKind::Test | StepKind::Lint)
        || step
            .command
            .split_whitespace()
            .any(|w| matches!(w, "build" | "run" | "bench"))
}

/// Per-repository limit on concurrent builds, shared by every worktree of the
/// repository in this process. Changing the limit applies to new permits;
/// builds already running finish.
/// Per repository: the configured limit and the semaphore enforcing it.
type Slots = HashMap<RepositoryId, (u32, Arc<Semaphore>)>;

#[derive(Default, Clone)]
pub struct BuildGate {
    slots: Arc<Mutex<Slots>>,
}

/// Held while a build runs; dropping it frees the slot.
#[derive(Debug)]
pub struct BuildPermit {
    _permit: OwnedSemaphorePermit,
    pub free_bytes: u64,
    pub env: BuildEnv,
}

impl BuildGate {
    pub fn new() -> Self {
        Self::default()
    }

    fn semaphore(&self, repo: RepositoryId, limit: u32) -> KitResult<Arc<Semaphore>> {
        let mut slots = self
            .slots
            .lock()
            .map_err(|_| ProjectKitError::Invalid("the build gate lock was poisoned".into()))?;
        let entry = slots
            .entry(repo)
            .or_insert_with(|| (limit, Arc::new(Semaphore::new(limit as usize))));
        if entry.0 != limit {
            *entry = (limit, Arc::new(Semaphore::new(limit as usize)));
        }
        Ok(entry.1.clone())
    }

    /// Check free space where the build writes (the shared folder, else the
    /// worktree), then wait for a build slot.
    pub async fn acquire(
        &self,
        repo: RepositoryId,
        settings: &BuildSettings,
        worktree: &Path,
        disk: &dyn DiskSpace,
    ) -> KitResult<BuildPermit> {
        settings.validate()?;
        let where_ = settings.target_dir.as_deref().unwrap_or(worktree);
        let free_bytes = check_free_space(disk, where_, settings.min_free_disk_gb)?;
        let sem = self.semaphore(repo, settings.max_parallel_builds)?;
        let permit = sem
            .acquire_owned()
            .await
            .map_err(|_| ProjectKitError::Conflict("the build gate was closed".into()))?;
        Ok(BuildPermit {
            _permit: permit,
            free_bytes,
            env: settings.build_env(),
        })
    }

    /// Builds of `repo` running now.
    pub fn running(&self, repo: RepositoryId) -> KitResult<u32> {
        let slots = self
            .slots
            .lock()
            .map_err(|_| ProjectKitError::Invalid("the build gate lock was poisoned".into()))?;
        Ok(slots
            .get(&repo)
            .map(|(limit, s)| {
                limit.saturating_sub(u32::try_from(s.available_permits()).unwrap_or(0))
            })
            .unwrap_or(0))
    }
}

/// `command` with the plan's required test-runner flags added after `--`
/// when it is a `cargo test` that lacks them. Flags already present are kept
/// as written; nothing is removed.
pub fn ensure_test_flags(command: &str, required: &[String]) -> String {
    let words: Vec<&str> = command.split_whitespace().collect();
    let is_cargo_test = words
        .first()
        .is_some_and(|w| *w == "cargo" || *w == "cargo.exe")
        && words
            .iter()
            .skip(1)
            .find(|w| !w.starts_with('-') && !w.starts_with('+'))
            == Some(&"test");
    if !is_cargo_test || required.is_empty() || command.contains('\n') {
        return command.to_string();
    }
    let sep = words.iter().position(|w| *w == "--");
    let present: Vec<&str> = sep.map(|i| words[i + 1..].to_vec()).unwrap_or_default();
    let missing: Vec<&String> = required
        .iter()
        .filter(|r| {
            let key = r.split('=').next().unwrap_or(r);
            !present.iter().any(|p| p.split('=').next() == Some(key))
        })
        .collect();
    if missing.is_empty() {
        return command.to_string();
    }
    let mut out = command.trim_end().to_string();
    if sep.is_none() {
        out.push_str(" --");
    }
    for m in missing {
        out.push(' ');
        out.push_str(m);
    }
    out
}
