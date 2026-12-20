//! What the recovery window can do while the database is closed.
//!
//! After several starts in a row that did not finish ([`starts`]), the desktop
//! opens a small window instead of the app. Everything here reads files only:
//! no [`crate::AppCore`], no database and no credential store, because any of
//! them may be what is broken.

pub mod starts;

use crate::backups::{self, BackupEntry};
use aai_core::CoreResult;
use serde::Serialize;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// How much of the newest log is shown; the folder has the rest.
pub const LOG_TAIL_BYTES: u64 = 64 * 1024;

/// The end of the newest log file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LogTail {
    pub file_name: String,
    pub text: String,
    /// The file is longer than what is shown.
    pub truncated: bool,
}

/// Every backup in the data folder, newest first, read without opening the database.
pub fn backup_files(data_dir: &Path) -> CoreResult<Vec<BackupEntry>> {
    backups::list_folders(
        &data_dir.join(backups::BACKUPS_DIR_NAME),
        &data_dir.join(aai_backup::SAFETY_DIR_NAME),
    )
}

/// The end of the newest `.log` file in `log_dir`; `None` when there is none.
pub fn newest_log(log_dir: &Path) -> std::io::Result<Option<LogTail>> {
    let Some(path) = newest_log_file(log_dir)? else {
        return Ok(None);
    };
    let mut file = std::fs::File::open(&path)?;
    let len = file.metadata()?.len();
    let truncated = len > LOG_TAIL_BYTES;
    if truncated {
        file.seek(SeekFrom::Start(len - LOG_TAIL_BYTES))?;
    }
    let mut bytes = Vec::new();
    file.take(LOG_TAIL_BYTES).read_to_end(&mut bytes)?;
    let text = String::from_utf8_lossy(&bytes);
    // The cut usually falls inside a line; start at the next whole one.
    let text = match text.split_once('\n') {
        Some((_, rest)) if truncated => rest.to_string(),
        _ => text.into_owned(),
    };
    Ok(Some(LogTail {
        file_name: path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default(),
        text,
        truncated,
    }))
}

fn newest_log_file(log_dir: &Path) -> std::io::Result<Option<PathBuf>> {
    let mut newest: Option<(SystemTime, PathBuf)> = None;
    for entry in std::fs::read_dir(log_dir)? {
        let entry = entry?;
        let path = entry.path();
        if path.extension().is_none_or(|e| e != "log") {
            continue;
        }
        let meta = entry.metadata()?;
        if !meta.is_file() {
            continue;
        }
        // The name carries the date, so it settles equal times.
        let candidate = (meta.modified()?, path);
        if newest.as_ref().is_none_or(|n| candidate > *n) {
            newest = Some(candidate);
        }
    }
    Ok(newest.map(|(_, path)| path))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_log_and_no_backup_is_an_empty_answer() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("notes.txt"), "x").unwrap();
        assert_eq!(newest_log(dir.path()).unwrap(), None);
        assert!(backup_files(dir.path()).unwrap().is_empty());
    }

    #[test]
    fn the_newest_log_is_shown_whole_when_short() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("americanai.2026-12-18.log"), "old\n").unwrap();
        std::fs::write(dir.path().join("americanai.2026-12-19.log"), "a\nb\n").unwrap();
        let log = newest_log(dir.path()).unwrap().unwrap();
        assert_eq!(log.file_name, "americanai.2026-12-19.log");
        assert_eq!((log.text.as_str(), log.truncated), ("a\nb\n", false));
    }

    #[test]
    fn a_long_log_is_cut_at_a_line_start() {
        let dir = tempfile::tempdir().unwrap();
        let line = "ż".repeat(50);
        let text = format!("{line}\n").repeat(2000);
        std::fs::write(dir.path().join("americanai.2026-12-19.log"), &text).unwrap();
        let log = newest_log(dir.path()).unwrap().unwrap();
        assert!(log.truncated && log.text.len() as u64 <= LOG_TAIL_BYTES);
        assert!(log.text.lines().all(|l| l == line));
    }
}
