//! Copying a backup out of the data folder to a place the owner chooses
//! (another disk, a USB stick, a synced folder).

use aai_backup::catalog::{descriptor_path, read_descriptor};
use aai_core::{CoreError, CoreResult};
use serde::Serialize;
use std::path::{Path, PathBuf};

/// A backup copied to the owner's folder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ExportedBackup {
    pub path: PathBuf,
    /// The plain-text descriptor copied beside it, so the copy is listed and
    /// recognised when restored from there.
    pub descriptor_path: PathBuf,
    pub size_bytes: u64,
}

/// Why a destination folder cannot be used, or `None` when it can.
pub fn destination_problem(dest: &Path, data_dir: &Path) -> Option<String> {
    if dest.as_os_str().is_empty() {
        return Some("enter the folder to copy the backup to".into());
    }
    if !dest.is_absolute() {
        return Some("enter a full path, for example D:\\Backups".into());
    }
    if !dest.is_dir() {
        return Some(format!("{} is not an existing folder", dest.display()));
    }
    let (Ok(dest), Ok(data)) = (std::path::absolute(dest), std::path::absolute(data_dir)) else {
        return Some("the path could not be resolved".into());
    };
    if is_within(&dest, &data) {
        return Some("choose a folder outside the AmericanAI data folder: a copy there is lost with the data it protects".into());
    }
    None
}

/// Copy `archive` and its descriptor into `dest`. The copy is written under a
/// temporary name and renamed when complete; an existing file is never
/// overwritten.
pub fn export_archive(archive: &Path, dest: &Path, data_dir: &Path) -> CoreResult<ExportedBackup> {
    if let Some(problem) = destination_problem(dest, data_dir) {
        return Err(CoreError::Invalid(problem));
    }
    let descriptor = read_descriptor(archive)
        .map_err(CoreError::from)?
        .ok_or_else(|| {
            CoreError::Invalid(format!(
                "{} is not a backup made by this app",
                archive.display()
            ))
        })?;
    let name = archive
        .file_name()
        .ok_or_else(|| CoreError::Invalid("the backup has no file name".into()))?;
    let target = dest.join(name);
    let target_descriptor = descriptor_path(&target);
    for existing in [&target, &target_descriptor] {
        if existing.exists() {
            return Err(CoreError::Conflict(format!(
                "{} already exists; nothing was overwritten",
                existing.display()
            )));
        }
    }
    copy_then_rename(archive, &target)?;
    if let Err(e) = copy_then_rename(&descriptor_path(archive), &target_descriptor) {
        // Without its descriptor the copy is not recognised; do not leave half an export.
        if let Err(cleanup) = std::fs::remove_file(&target) {
            tracing::error!(path = %target.display(), error = %cleanup, "could not remove a partial export");
        }
        return Err(e);
    }
    let size_bytes = std::fs::metadata(&target)
        .map_err(|e| io("inspect", &target, e))?
        .len();
    if size_bytes != descriptor.size_bytes
        || read_descriptor(&target).map_err(CoreError::from)?.is_none()
    {
        return Err(CoreError::Storage(format!(
            "the copy at {} does not match the backup ({} of {} bytes)",
            target.display(),
            size_bytes,
            descriptor.size_bytes
        )));
    }
    Ok(ExportedBackup {
        path: target,
        descriptor_path: target_descriptor,
        size_bytes,
    })
}

fn copy_then_rename(from: &Path, to: &Path) -> CoreResult<()> {
    let mut partial = to.as_os_str().to_owned();
    partial.push(".partial");
    let partial = PathBuf::from(partial);
    let result = (|| {
        std::fs::copy(from, &partial).map_err(|e| io("copy", from, e))?;
        // Flushing needs write access on Windows.
        std::fs::OpenOptions::new()
            .write(true)
            .open(&partial)
            .and_then(|f| f.sync_all())
            .map_err(|e| io("flush", &partial, e))?;
        std::fs::rename(&partial, to).map_err(|e| io("rename", &partial, e))
    })();
    if result.is_err()
        && partial.exists()
        && let Err(e) = std::fs::remove_file(&partial)
    {
        tracing::error!(path = %partial.display(), error = %e, "could not remove a partial copy");
    }
    result
}

fn io(action: &str, path: &Path, e: std::io::Error) -> CoreError {
    CoreError::Storage(format!("could not {action} {}: {e}", path.display()))
}

/// `child` equals `parent` or lies below it (case-insensitive on Windows).
fn is_within(child: &Path, parent: &Path) -> bool {
    let norm = |p: &Path| -> Vec<String> {
        p.components()
            .map(|c| {
                let s = c.as_os_str().to_string_lossy().into_owned();
                if cfg!(windows) { s.to_lowercase() } else { s }
            })
            .collect()
    };
    let (c, p) = (norm(child), norm(parent));
    c.len() >= p.len() && c[..p.len()] == p[..]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn destinations_are_validated() {
        let data = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        assert!(destination_problem(Path::new(""), data.path()).is_some());
        assert!(destination_problem(Path::new("relative\\folder"), data.path()).is_some());
        assert!(destination_problem(&other.path().join("missing"), data.path()).is_some());
        let inside = data.path().join("backups");
        std::fs::create_dir_all(&inside).unwrap();
        assert!(
            destination_problem(&inside, data.path())
                .unwrap()
                .contains("outside")
        );
        assert!(destination_problem(data.path(), data.path()).is_some());
        assert_eq!(destination_problem(other.path(), data.path()), None);
    }

    #[test]
    fn a_file_without_a_descriptor_is_not_exported() {
        let data = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        let stray = data.path().join("x.aaibak");
        std::fs::write(&stray, b"x").unwrap();
        let refused = export_archive(&stray, other.path(), data.path());
        assert!(matches!(refused, Err(CoreError::Invalid(_))), "{refused:?}");
        assert!(std::fs::read_dir(other.path()).unwrap().next().is_none());
    }
}
