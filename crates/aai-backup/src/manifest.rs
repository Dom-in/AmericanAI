//! The archive manifest: what a backup contains, described in a
//! machine-independent way.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

use crate::error::{BackupError, BackupResult};
use crate::paths::{DB_ENTRY, EntryKind, classify_entry, entry_path_problem, root_name_problem};
use crate::secrets::SecretReference;

/// Value of [`Manifest::format`].
pub const ARCHIVE_FORMAT: &str = "americanai.backup";
/// Highest archive format version this build writes and reads.
pub const ARCHIVE_FORMAT_VERSION: u32 = 1;
/// File extension of archives.
pub const ARCHIVE_EXTENSION: &str = "aaibak";
/// Upper bound on the manifest's serialized size when reading an archive.
pub(crate) const MAX_MANIFEST_BYTES: u64 = 512 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BackupKind {
    /// Started by the user.
    Manual,
    /// Started by the schedule.
    Scheduled,
    /// Taken automatically before a restore replaces the current state.
    Safety,
    /// Taken automatically before pending schema migrations run.
    PreMigration,
}

impl BackupKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Manual => "manual",
            Self::Scheduled => "scheduled",
            Self::Safety => "safety",
            Self::PreMigration => "pre_migration",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "manual" => Some(Self::Manual),
            "scheduled" => Some(Self::Scheduled),
            "safety" => Some(Self::Safety),
            "pre_migration" => Some(Self::PreMigration),
            _ => None,
        }
    }
}

/// One applied schema migration, as recorded by the migrator.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MigrationRecord {
    pub version: i64,
    pub description: String,
    /// Hex of the migrator's checksum of the migration's SQL.
    pub checksum: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileEntry {
    /// Archive path: `/`-separated, relative, machine independent.
    pub path: String,
    pub size: u64,
    /// Lowercase hex SHA-256 of the file's bytes.
    pub sha256: String,
    /// Modification time of the source file, restored on extraction.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub modified: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RootManifest {
    pub name: String,
    /// `false` when the root's directory did not exist at backup time. A
    /// restore leaves the target of an absent root untouched.
    pub present: bool,
    /// Exclusion patterns that were in force.
    pub exclude: Vec<String>,
    pub file_count: u64,
    pub total_bytes: u64,
}

/// Something that exists under a root but is not part of the backup.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkippedEntry {
    /// Archive-style path (`roots/<name>/...`); lossy if the real name was not valid Unicode.
    pub path: String,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manifest {
    /// Always [`ARCHIVE_FORMAT`].
    pub format: String,
    pub format_version: u32,
    pub backup_id: String,
    pub kind: BackupKind,
    /// Version of the application build that wrote the archive.
    pub app_version: String,
    pub created_at: DateTime<Utc>,
    /// Whether the archive file is passphrase-encrypted.
    pub encrypted: bool,
    /// Schema version of the database copy: the applied migrations, in order.
    pub schema: Vec<MigrationRecord>,
    /// The database copy (path is always [`DB_ENTRY`]).
    pub database: FileEntry,
    /// Rows per table at snapshot time; checked again when the copy is opened.
    pub row_counts: BTreeMap<String, i64>,
    pub roots: Vec<RootManifest>,
    /// Every data-root file in the archive, in archive order.
    pub files: Vec<FileEntry>,
    /// Directories that contained no archived file, recreated on restore.
    #[serde(default)]
    pub empty_dirs: Vec<String>,
    /// Files and directories excluded by a pattern (an excluded directory is listed once).
    #[serde(default)]
    pub excluded: Vec<SkippedEntry>,
    /// Files that could not be included (unreadable, links, unrepresentable names).
    #[serde(default)]
    pub skipped: Vec<SkippedEntry>,
    /// Archive entries that are present but incomplete (the source file
    /// changed while it was being read) and must be ignored.
    #[serde(default)]
    pub discarded_entries: Vec<String>,
    /// Size of the database copy plus all files, uncompressed.
    pub total_bytes: u64,
    /// References to secrets held by the OS credential store. Values are never
    /// in an archive; after a restore on another machine these are the
    /// credentials the user must enter again.
    #[serde(default)]
    pub secret_refs: Vec<SecretReference>,
}

impl Manifest {
    pub fn latest_schema_version(&self) -> Option<i64> {
        self.schema.iter().map(|m| m.version).max()
    }

    pub fn root(&self, name: &str) -> Option<&RootManifest> {
        self.roots.iter().find(|r| r.name == name)
    }

    /// Structural validation of a manifest read from an archive. Hashes are
    /// checked against the data separately.
    pub fn validate(&self) -> BackupResult<()> {
        let bad = |m: String| Err(BackupError::BadManifest(m));
        if self.format != ARCHIVE_FORMAT {
            return bad(format!("unknown format {:?}", self.format));
        }
        if self.format_version == 0 || self.format_version > ARCHIVE_FORMAT_VERSION {
            return Err(BackupError::UnsupportedFormat {
                found: self.format_version,
                supported: ARCHIVE_FORMAT_VERSION,
            });
        }
        if self.backup_id.is_empty()
            || self.backup_id.len() > 64
            || !self
                .backup_id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-')
        {
            return bad("malformed backup id".into());
        }
        if self.database.path != DB_ENTRY {
            return bad(format!("database entry must be {DB_ENTRY}"));
        }
        check_sha256(&self.database)?;

        let mut root_names = BTreeSet::new();
        for root in &self.roots {
            if let Some(problem) = root_name_problem(&root.name) {
                return bad(format!("root {:?}: {problem}", root.name));
            }
            if !root_names.insert(root.name.as_str()) {
                return bad(format!("duplicate root {:?}", root.name));
            }
        }

        let mut per_root: BTreeMap<&str, (u64, u64)> = BTreeMap::new();
        let mut seen = BTreeSet::new();
        let mut total = self.database.size;
        for file in &self.files {
            check_sha256(file)?;
            let root = self.root_of(&file.path)?;
            if !seen.insert(file.path.as_str()) {
                return bad(format!("duplicate file entry {:?}", file.path));
            }
            let slot = per_root.entry(root).or_default();
            slot.0 += 1;
            slot.1 = slot
                .1
                .checked_add(file.size)
                .ok_or_else(|| BackupError::BadManifest("size overflow".into()))?;
            total = total
                .checked_add(file.size)
                .ok_or_else(|| BackupError::BadManifest("size overflow".into()))?;
        }
        if total != self.total_bytes {
            return bad(format!(
                "total_bytes is {} but the entries add up to {total}",
                self.total_bytes
            ));
        }
        for root in &self.roots {
            let (count, bytes) = per_root
                .get(root.name.as_str())
                .copied()
                .unwrap_or_default();
            if count != root.file_count || bytes != root.total_bytes {
                return bad(format!(
                    "root {:?} totals do not match its file list",
                    root.name
                ));
            }
            if !root.present && count != 0 {
                return bad(format!(
                    "root {:?} is marked absent but has files",
                    root.name
                ));
            }
        }
        for dir in &self.empty_dirs {
            self.root_of(dir)?;
            if seen.contains(dir.as_str()) {
                return bad(format!(
                    "{dir:?} is listed both as a file and as a directory"
                ));
            }
        }
        for entry in &self.discarded_entries {
            self.root_of(entry)?;
            if seen.contains(entry.as_str()) {
                return bad(format!(
                    "{entry:?} is listed both as a file and as discarded"
                ));
            }
        }
        let mut versions = BTreeSet::new();
        for m in &self.schema {
            if !versions.insert(m.version) {
                return bad(format!("duplicate schema migration {}", m.version));
            }
        }
        Ok(())
    }

    /// The (declared, present) root an archive path belongs to.
    fn root_of<'a>(&'a self, path: &str) -> BackupResult<&'a str> {
        if let Some(problem) = entry_path_problem(path) {
            return Err(BackupError::UnsafeEntry {
                entry: path.chars().take(200).collect(),
                reason: problem,
            });
        }
        match classify_entry(path) {
            Ok(EntryKind::RootFile { root, .. }) => {
                match self.roots.iter().find(|r| r.name == root) {
                    Some(r) if r.present => Ok(r.name.as_str()),
                    Some(_) => Err(BackupError::BadManifest(format!(
                        "{path:?} belongs to a root marked absent"
                    ))),
                    None => Err(BackupError::BadManifest(format!(
                        "{path:?} belongs to an undeclared root"
                    ))),
                }
            }
            Ok(_) | Err(BackupError::UnexpectedEntry(_)) => Err(BackupError::BadManifest(format!(
                "{path:?} is not a data-root path"
            ))),
            Err(e) => Err(e),
        }
    }
}

fn check_sha256(file: &FileEntry) -> BackupResult<()> {
    if file.sha256.len() == 64
        && file
            .sha256
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        Ok(())
    } else {
        Err(BackupError::BadManifest(format!(
            "malformed SHA-256 for {:?}",
            file.path
        )))
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn sample() -> Manifest {
        let h = "a".repeat(64);
        Manifest {
            format: ARCHIVE_FORMAT.into(),
            format_version: ARCHIVE_FORMAT_VERSION,
            backup_id: "0190-test".into(),
            kind: BackupKind::Manual,
            app_version: "0.1.0".into(),
            created_at: "2026-01-02T03:04:05Z".parse().unwrap(),
            encrypted: false,
            schema: vec![MigrationRecord {
                version: 1,
                description: "foundation".into(),
                checksum: "00".into(),
            }],
            database: FileEntry {
                path: DB_ENTRY.into(),
                size: 10,
                sha256: h.clone(),
                modified: None,
            },
            row_counts: BTreeMap::new(),
            roots: vec![
                RootManifest {
                    name: "w".into(),
                    present: true,
                    exclude: vec![],
                    file_count: 1,
                    total_bytes: 5,
                },
                RootManifest {
                    name: "gone".into(),
                    present: false,
                    exclude: vec![],
                    file_count: 0,
                    total_bytes: 0,
                },
            ],
            files: vec![FileEntry {
                path: "roots/w/a.txt".into(),
                size: 5,
                sha256: h,
                modified: None,
            }],
            empty_dirs: vec!["roots/w/empty".into()],
            excluded: vec![],
            skipped: vec![],
            discarded_entries: vec![],
            total_bytes: 15,
            secret_refs: vec![],
        }
    }

    #[test]
    fn a_consistent_manifest_validates_and_roundtrips() {
        let m = sample();
        m.validate().unwrap();
        let back: Manifest = serde_json::from_str(&serde_json::to_string(&m).unwrap()).unwrap();
        assert_eq!(back, m);
        assert_eq!(m.latest_schema_version(), Some(1));
    }

    #[test]
    fn inconsistent_manifests_are_rejected() {
        type Edit = Box<dyn Fn(&mut Manifest)>;
        let cases: Vec<(&str, Edit)> = vec![
            ("format", Box::new(|m| m.format = "zip".into())),
            ("total", Box::new(|m| m.total_bytes = 16)),
            (
                "db path",
                Box::new(|m| m.database.path = "db/other.db".into()),
            ),
            ("hash", Box::new(|m| m.files[0].sha256 = "xyz".into())),
            (
                "uppercase hash",
                Box::new(|m| m.files[0].sha256 = "A".repeat(64)),
            ),
            (
                "traversal",
                Box::new(|m| m.files[0].path = "roots/w/../../x".into()),
            ),
            (
                "undeclared root",
                Box::new(|m| m.files[0].path = "roots/other/a.txt".into()),
            ),
            (
                "absent root",
                Box::new(|m| m.files[0].path = "roots/gone/a.txt".into()),
            ),
            (
                "not a root path",
                Box::new(|m| m.files[0].path = DB_ENTRY.into()),
            ),
            (
                "duplicate",
                Box::new(|m| {
                    let f = m.files[0].clone();
                    m.files.push(f);
                }),
            ),
            ("root totals", Box::new(|m| m.roots[0].file_count = 2)),
            (
                "bad root name",
                Box::new(|m| m.roots[1].name = "../x".into()),
            ),
            (
                "empty dir traversal",
                Box::new(|m| m.empty_dirs = vec!["roots/w/../x".into()]),
            ),
            (
                "discarded and listed",
                Box::new(|m| m.discarded_entries = vec!["roots/w/a.txt".into()]),
            ),
            ("backup id", Box::new(|m| m.backup_id = "../x".into())),
            (
                "duplicate migration",
                Box::new(|m| {
                    let r = m.schema[0].clone();
                    m.schema.push(r);
                }),
            ),
        ];
        for (name, mutate) in cases {
            let mut m = sample();
            mutate(&mut m);
            assert!(m.validate().is_err(), "{name} must be rejected");
        }
    }

    #[test]
    fn newer_format_version_is_a_distinct_error() {
        let mut m = sample();
        m.format_version = ARCHIVE_FORMAT_VERSION + 1;
        assert!(matches!(
            m.validate(),
            Err(BackupError::UnsupportedFormat { .. })
        ));
    }
}
