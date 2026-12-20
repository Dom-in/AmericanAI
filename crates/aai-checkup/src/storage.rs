//! Storage health: how big the database and the data folder are, how fast
//! they grow, which tables take the space, and what the retention rules the
//! owner may apply would remove.
//!
//! Read-only, like the rest of this crate. Growth comes from real
//! measurements the application saved earlier ([`StorageSample`]); with
//! fewer than two of them it is reported as not known yet, never guessed.

use aai_storage::maintenance::{self, DbSize, RetentionCount, RetentionKind, TableSize};
use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;
use std::path::{Path, PathBuf};

/// Tables listed as the largest.
pub const LARGEST_TABLES: usize = 8;

/// Samples older than this are not used for the growth rate.
pub const GROWTH_WINDOW_DAYS: i64 = 30;

/// A folder walk stops after this many entries; the size is then a lower bound.
pub const MAX_WALK_ENTRIES: u64 = 2_000_000;

/// One measurement of the database and the data folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct StorageSample {
    pub at: DateTime<Utc>,
    pub db_bytes: u64,
    /// `None` when the data folder was not measured (in-memory database).
    pub data_bytes: Option<u64>,
}

/// Bytes per day between the oldest and newest usable sample. Negative when
/// the size went down (a compaction or a deletion).
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Growth {
    pub from: DateTime<Utc>,
    pub to: DateTime<Utc>,
    pub samples: usize,
    pub db_bytes_per_day: f64,
    pub data_bytes_per_day: Option<f64>,
}

/// Growth over the last [`GROWTH_WINDOW_DAYS`]; `None` until two samples at
/// different times exist.
pub fn growth(samples: &[StorageSample], now: DateTime<Utc>) -> Option<Growth> {
    let since = now - Duration::days(GROWTH_WINDOW_DAYS);
    let mut usable: Vec<&StorageSample> = samples.iter().filter(|s| s.at >= since).collect();
    usable.sort_by_key(|s| s.at);
    let (first, last) = (*usable.first()?, *usable.last()?);
    let seconds = (last.at - first.at).num_seconds();
    if usable.len() < 2 || seconds <= 0 {
        return None;
    }
    let days = seconds as f64 / 86_400.0;
    let per_day = |a: u64, b: u64| (b as f64 - a as f64) / days;
    Some(Growth {
        from: first.at,
        to: last.at,
        samples: usable.len(),
        db_bytes_per_day: per_day(first.db_bytes, last.db_bytes),
        data_bytes_per_day: match (first.data_bytes, last.data_bytes) {
            (Some(a), Some(b)) => Some(per_day(a, b)),
            _ => None,
        },
    })
}

/// The size of a folder and everything in it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct FolderSize {
    pub bytes: u64,
    pub files: u64,
    /// The walk stopped at [`MAX_WALK_ENTRIES`]: `bytes` is a lower bound.
    pub truncated: bool,
    /// Entries that could not be read (skipped, not counted).
    pub unreadable: u64,
}

/// Walk `root` (blocking). Links are not followed. A missing folder is 0.
pub fn folder_size(root: &Path) -> FolderSize {
    let mut out = FolderSize {
        bytes: 0,
        files: 0,
        truncated: false,
        unreadable: 0,
    };
    let mut stack: Vec<PathBuf> = vec![root.to_path_buf()];
    let mut seen: u64 = 0;
    while let Some(dir) = stack.pop() {
        let entries = match std::fs::read_dir(&dir) {
            Ok(e) => e,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(_) => {
                out.unreadable += 1;
                continue;
            }
        };
        for entry in entries {
            seen += 1;
            if seen > MAX_WALK_ENTRIES {
                out.truncated = true;
                return out;
            }
            let Ok(entry) = entry else {
                out.unreadable += 1;
                continue;
            };
            match entry.file_type() {
                Ok(t) if t.is_dir() => stack.push(entry.path()),
                Ok(t) if t.is_file() => match entry.metadata() {
                    Ok(m) => {
                        out.bytes += m.len();
                        out.files += 1;
                    }
                    Err(_) => out.unreadable += 1,
                },
                Ok(_) => {}
                Err(_) => out.unreadable += 1,
            }
        }
    }
    out
}

/// One part of the data folder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FolderPart {
    /// The folder's name inside the data folder (`workspaces`, `undo`, ...)
    /// or `database` for the database file with its journal files.
    pub name: String,
    pub size: FolderSize,
}

/// The data folder, total and by part.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DataFolder {
    pub path: String,
    pub total: FolderSize,
    /// Largest first.
    pub parts: Vec<FolderPart>,
}

/// Measure the data folder (blocking): every top-level entry on its own,
/// the database file and its `-wal`/`-shm` files together.
pub fn measure_data_folder(data_dir: &Path, db_file_name: &str) -> DataFolder {
    let mut parts: Vec<FolderPart> = Vec::new();
    let mut database = FolderSize {
        bytes: 0,
        files: 0,
        truncated: false,
        unreadable: 0,
    };
    let mut loose = database;
    let mut unreadable = 0;
    match std::fs::read_dir(data_dir) {
        Ok(entries) => {
            for entry in entries {
                let Ok(entry) = entry else {
                    unreadable += 1;
                    continue;
                };
                let name = entry.file_name().to_string_lossy().into_owned();
                let Ok(t) = entry.file_type() else {
                    unreadable += 1;
                    continue;
                };
                if t.is_dir() {
                    parts.push(FolderPart {
                        size: folder_size(&entry.path()),
                        name,
                    });
                } else if t.is_file() {
                    let len = entry.metadata().map(|m| m.len()).unwrap_or_else(|_| {
                        unreadable += 1;
                        0
                    });
                    let target = if name.starts_with(db_file_name) {
                        &mut database
                    } else {
                        &mut loose
                    };
                    target.bytes += len;
                    target.files += 1;
                }
            }
        }
        Err(_) => unreadable += 1,
    }
    parts.push(FolderPart {
        name: "database".into(),
        size: database,
    });
    if loose.files > 0 {
        parts.push(FolderPart {
            name: "other files".into(),
            size: loose,
        });
    }
    parts.sort_by(|a, b| b.size.bytes.cmp(&a.size.bytes).then(a.name.cmp(&b.name)));
    let total = FolderSize {
        bytes: parts.iter().map(|p| p.size.bytes).sum(),
        files: parts.iter().map(|p| p.size.files).sum(),
        truncated: parts.iter().any(|p| p.size.truncated),
        unreadable: unreadable + parts.iter().map(|p| p.size.unreadable).sum::<u64>(),
    };
    DataFolder {
        path: data_dir.display().to_string(),
        total,
        parts,
    }
}

/// What a retention rule of `days` would remove now.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct RetentionPreview {
    pub kind: RetentionKind,
    /// The owner's chosen age in days; `None` = keep forever (the default).
    pub keep_days: Option<u32>,
    /// What deleting now would remove; `None` when kept forever.
    pub would_remove: Option<RetentionCount>,
}

/// The database part of a storage report.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DbReport {
    pub size: DbSize,
    pub bytes: u64,
    pub free_bytes: u64,
    pub largest_tables: Vec<TableSize>,
}

/// Database size and largest tables.
pub async fn database(pool: &SqlitePool) -> crate::CheckResult<DbReport> {
    let size = maintenance::db_size(pool).await?;
    let largest_tables = maintenance::largest_tables(pool, LARGEST_TABLES).await?;
    Ok(DbReport {
        bytes: size.bytes(),
        free_bytes: size.free_bytes(),
        size,
        largest_tables,
    })
}

/// What each retention rule would remove with the owner's chosen ages.
pub async fn retention_previews(
    pool: &SqlitePool,
    keep: &[(RetentionKind, Option<u32>)],
    now: DateTime<Utc>,
) -> crate::CheckResult<Vec<RetentionPreview>> {
    let mut out = Vec::new();
    for &(kind, keep_days) in keep {
        let would_remove = match keep_days {
            None => None,
            Some(days) => Some(
                maintenance::retention_count(pool, kind, now - Duration::days(days.into())).await?,
            ),
        };
        out.push(RetentionPreview {
            kind,
            keep_days,
            would_remove,
        });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(hours_ago: i64, db: u64, data: Option<u64>, now: DateTime<Utc>) -> StorageSample {
        StorageSample {
            at: now - Duration::hours(hours_ago),
            db_bytes: db,
            data_bytes: data,
        }
    }

    #[test]
    fn growth_needs_two_samples_at_different_times() {
        let now = Utc::now();
        assert_eq!(growth(&[], now), None);
        assert_eq!(growth(&[sample(1, 10, None, now)], now), None);
        let same = sample(1, 10, None, now);
        assert_eq!(growth(&[same, same], now), None);
    }

    #[test]
    fn growth_is_per_day_over_the_window_and_may_be_negative() {
        let now = Utc::now();
        let g = growth(
            &[
                sample(48, 1_000, Some(10_000), now),
                sample(24, 1_500, Some(10_500), now),
                sample(0, 3_000, Some(14_000), now),
                // Outside the window: ignored.
                sample(24 * 40, 1, Some(1), now),
            ],
            now,
        )
        .unwrap();
        assert_eq!(g.samples, 3);
        assert!((g.db_bytes_per_day - 1_000.0).abs() < 1e-6, "{g:?}");
        assert!((g.data_bytes_per_day.unwrap() - 2_000.0).abs() < 1e-6);
        let shrank = growth(
            &[sample(24, 2_000, None, now), sample(0, 1_000, None, now)],
            now,
        )
        .unwrap();
        assert!(shrank.db_bytes_per_day < 0.0);
        assert_eq!(shrank.data_bytes_per_day, None);
    }

    #[test]
    fn the_data_folder_is_measured_by_part() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::write(root.join("americanai.db"), vec![0u8; 100]).unwrap();
        std::fs::write(root.join("americanai.db-wal"), vec![0u8; 20]).unwrap();
        std::fs::create_dir_all(root.join("workspaces").join("a").join("b")).unwrap();
        std::fs::write(
            root.join("workspaces").join("a").join("b").join("f"),
            vec![0u8; 300],
        )
        .unwrap();
        std::fs::create_dir_all(root.join("undo")).unwrap();
        std::fs::write(root.join("notes.txt"), b"hi").unwrap();

        let m = measure_data_folder(root, "americanai.db");
        assert_eq!(m.total.bytes, 422);
        assert!(!m.total.truncated);
        let names: Vec<_> = m.parts.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, vec!["workspaces", "database", "other files", "undo"]);
        assert_eq!(m.parts[1].size.bytes, 120);
        assert_eq!(folder_size(&root.join("missing")).bytes, 0);
    }
}
