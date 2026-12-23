//! The plain-text descriptor written next to every archive, and the listing
//! of a destination folder built from those descriptors.
//!
//! An encrypted archive's manifest cannot be read without the passphrase, so
//! retention could not otherwise tell which files in a folder are backups,
//! when they were made or whether they were verified. The descriptor carries
//! exactly that - identity, time, size, hash, verification state - and
//! nothing about the archive's contents (no file names, no secret
//! references). Retention only ever deletes files that are identified by a
//! matching descriptor; any other file in the destination folder is left
//! alone.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

use crate::error::{BackupError, BackupResult};
use crate::fsutil::{sibling_with_suffix, write_atomic};
use crate::manifest::{ARCHIVE_EXTENSION, BackupKind};

pub const DESCRIPTOR_FORMAT: &str = "americanai.backup.descriptor";
pub const DESCRIPTOR_VERSION: u32 = 1;
const DESCRIPTOR_SUFFIX: &str = ".json";
const MAX_DESCRIPTOR_BYTES: u64 = 64 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArchiveDescriptor {
    pub format: String,
    pub version: u32,
    pub backup_id: String,
    pub kind: BackupKind,
    /// File name of the archive this descriptor belongs to.
    pub file_name: String,
    pub size_bytes: u64,
    /// SHA-256 of the archive file.
    pub archive_sha256: String,
    pub encrypted: bool,
    pub created_at: DateTime<Utc>,
    pub app_version: String,
    /// Highest applied schema migration in the archived database.
    pub schema_version: Option<i64>,
    /// Uncompressed size of the archived data.
    pub content_bytes: u64,
    /// When the finished archive last passed a full verification.
    pub verified_at: Option<DateTime<Utc>>,
}

/// An archive in a destination folder, identified by its descriptor.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CatalogEntry {
    pub path: PathBuf,
    pub descriptor: ArchiveDescriptor,
}

impl CatalogEntry {
    pub fn is_verified(&self) -> bool {
        self.descriptor.verified_at.is_some()
    }
}

pub fn descriptor_path(archive: &Path) -> PathBuf {
    sibling_with_suffix(archive, DESCRIPTOR_SUFFIX)
}

/// What a new archive's file name starts with.
pub(crate) const FILE_PREFIX: &str = "rivobot-";

/// What the names of archives this crate wrote start with: the current
/// prefix, and the one from before the app was renamed. Archives are
/// listed, restored and pruned by their descriptors, so both kinds are
/// handled the same; the prefix only matters where a file has none yet
/// (an unfinished `.partial`).
pub(crate) const FILE_PREFIXES: &[&str] = &[FILE_PREFIX, "americanai-"];

/// `rivobot-<kind>-<UTC timestamp>-<id suffix>.aaibak` (`americanai-` before
/// the rename; see [`FILE_PREFIXES`]).
pub(crate) fn archive_file_name(
    kind: BackupKind,
    created_at: DateTime<Utc>,
    backup_id: &str,
) -> String {
    let compact: String = backup_id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect();
    let suffix = &compact[compact.len().saturating_sub(8)..];
    format!(
        "{FILE_PREFIX}{}-{}-{}.{}",
        kind.as_str().replace('_', "-"),
        created_at.format("%Y%m%dT%H%M%SZ"),
        suffix,
        ARCHIVE_EXTENSION
    )
}

pub(crate) fn write_descriptor(archive: &Path, descriptor: &ArchiveDescriptor) -> BackupResult<()> {
    write_atomic(
        &descriptor_path(archive),
        &serde_json::to_vec_pretty(descriptor)?,
    )
}

/// The descriptor of `archive`, if it has a valid one that matches the file
/// (same name, same size). `Ok(None)` means "not identifiable as one of ours".
pub fn read_descriptor(archive: &Path) -> BackupResult<Option<ArchiveDescriptor>> {
    let path = descriptor_path(archive);
    let meta = match fs::metadata(&path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(BackupError::io_at("inspect", &path, e)),
    };
    if !meta.is_file() || meta.len() > MAX_DESCRIPTOR_BYTES {
        return Ok(None);
    }
    let bytes = fs::read(&path).map_err(|e| BackupError::io_at("read", &path, e))?;
    let Ok(descriptor) = serde_json::from_slice::<ArchiveDescriptor>(&bytes) else {
        return Ok(None);
    };
    if descriptor.format != DESCRIPTOR_FORMAT
        || descriptor.version == 0
        || descriptor.version > DESCRIPTOR_VERSION
    {
        return Ok(None);
    }
    let archive_meta = match fs::symlink_metadata(archive) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(BackupError::io_at("inspect", archive, e)),
    };
    let name_matches =
        archive.file_name().and_then(|n| n.to_str()) == Some(descriptor.file_name.as_str());
    if !archive_meta.is_file() || !name_matches || archive_meta.len() != descriptor.size_bytes {
        return Ok(None);
    }
    Ok(Some(descriptor))
}

/// Record a successful verification in an archive's descriptor.
pub(crate) fn mark_verified(archive: &Path, at: DateTime<Utc>) -> BackupResult<bool> {
    match read_descriptor(archive)? {
        Some(mut descriptor) => {
            descriptor.verified_at = Some(at);
            write_descriptor(archive, &descriptor)?;
            Ok(true)
        }
        None => Ok(false),
    }
}

/// Archives in `dir` that carry a matching descriptor, newest first. A
/// missing folder is an empty catalog. Subfolders are not searched.
pub fn scan_destination(dir: &Path) -> BackupResult<Vec<CatalogEntry>> {
    let listing = match fs::read_dir(dir) {
        Ok(l) => l,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(BackupError::io_at("list", dir, e)),
    };
    let mut out = Vec::new();
    for entry in listing {
        let path = entry
            .map_err(|e| BackupError::io_at("list", dir, e))?
            .path();
        if path.extension().and_then(|e| e.to_str()) != Some(ARCHIVE_EXTENSION) {
            continue;
        }
        if let Some(descriptor) = read_descriptor(&path)? {
            out.push(CatalogEntry { path, descriptor });
        }
    }
    out.sort_by(|a, b| {
        b.descriptor
            .created_at
            .cmp(&a.descriptor.created_at)
            .then_with(|| b.descriptor.backup_id.cmp(&a.descriptor.backup_id))
    });
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn descriptor(name: &str, size: u64) -> ArchiveDescriptor {
        ArchiveDescriptor {
            format: DESCRIPTOR_FORMAT.into(),
            version: DESCRIPTOR_VERSION,
            backup_id: "id-1".into(),
            kind: BackupKind::Scheduled,
            file_name: name.into(),
            size_bytes: size,
            archive_sha256: "0".repeat(64),
            encrypted: false,
            created_at: "2026-03-01T10:00:00Z".parse().unwrap(),
            app_version: "0.1.0".into(),
            schema_version: Some(20),
            content_bytes: 1,
            verified_at: None,
        }
    }

    #[test]
    fn file_names_are_sortable_and_carry_the_kind() {
        let at = "2026-03-01T10:20:30Z".parse().unwrap();
        assert_eq!(
            archive_file_name(
                BackupKind::PreMigration,
                at,
                "0190a1b2-c3d4-7e5f-8a9b-0c1d2e3f4a5b"
            ),
            "rivobot-pre-migration-20260301T102030Z-2e3f4a5b.aaibak"
        );
    }

    #[test]
    fn archives_under_the_old_and_the_new_name_are_both_catalogued() {
        let dir = tempfile::tempdir().unwrap();
        for name in [
            "americanai-scheduled-20260101T000000Z-0badf00d.aaibak",
            "rivobot-scheduled-20260102T000000Z-deadbeef.aaibak",
        ] {
            let path = dir.path().join(name);
            fs::write(&path, b"12345").unwrap();
            write_descriptor(&path, &descriptor(name, 5)).unwrap();
        }
        let mut found: Vec<String> = scan_destination(dir.path())
            .unwrap()
            .into_iter()
            .map(|a| a.descriptor.file_name)
            .collect();
        found.sort();
        assert_eq!(
            found,
            [
                "americanai-scheduled-20260101T000000Z-0badf00d.aaibak",
                "rivobot-scheduled-20260102T000000Z-deadbeef.aaibak"
            ]
        );
    }

    #[test]
    fn only_files_with_a_matching_descriptor_are_catalogued() {
        let dir = tempfile::tempdir().unwrap();
        let ours = dir.path().join("a.aaibak");
        fs::write(&ours, b"12345").unwrap();
        write_descriptor(&ours, &descriptor("a.aaibak", 5)).unwrap();

        // Same extension but no descriptor, wrong size, wrong name, garbage descriptor, other files.
        fs::write(dir.path().join("stranger.aaibak"), b"x").unwrap();
        let resized = dir.path().join("resized.aaibak");
        fs::write(&resized, b"123456").unwrap();
        write_descriptor(&resized, &descriptor("resized.aaibak", 5)).unwrap();
        let renamed = dir.path().join("renamed.aaibak");
        fs::write(&renamed, b"12345").unwrap();
        write_descriptor(&renamed, &descriptor("original.aaibak", 5)).unwrap();
        let garbage = dir.path().join("garbage.aaibak");
        fs::write(&garbage, b"12345").unwrap();
        fs::write(descriptor_path(&garbage), b"{not json").unwrap();
        fs::write(dir.path().join("holiday.jpg"), b"x").unwrap();

        let found = scan_destination(dir.path()).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].path, ours);
        assert!(!found[0].is_verified());

        assert!(mark_verified(&ours, "2026-03-02T00:00:00Z".parse().unwrap()).unwrap());
        assert!(scan_destination(dir.path()).unwrap()[0].is_verified());
        assert!(!mark_verified(&dir.path().join("stranger.aaibak"), aai_core::now()).unwrap());
        assert!(
            scan_destination(&dir.path().join("missing"))
                .unwrap()
                .is_empty()
        );
    }
}
