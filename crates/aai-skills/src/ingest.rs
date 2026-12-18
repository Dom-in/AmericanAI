//! Bringing untrusted package content into a staging directory.
//!
//! Two entry points, one contract: [`extract_zip`] and [`copy_folder`] write
//! only regular files, only at validated relative paths inside `dest`, and
//! stop with an error the moment a size, count or compression-ratio limit is
//! crossed. Entries that are individually unsafe (escaping paths, links) are
//! not written and are reported as findings for the reviewer, so one bad entry
//! is visible rather than silently dropped.
//!
//! Limits are checked against bytes actually produced while decompressing,
//! never against the sizes an archive declares about itself.

use crate::error::{SkillError, SkillResult};
use crate::limits::Limits;
use crate::paths::{link_kind, normalize_relative};
use crate::scan::{Finding, FindingKind, Severity};
use std::collections::BTreeSet;
use std::fs;
use std::io::{Read, Write};
use std::path::Path;

/// What an ingest wrote and what it refused.
#[derive(Debug, Default)]
pub struct Ingest {
    pub findings: Vec<Finding>,
    pub files_written: usize,
    pub bytes_written: u64,
}

struct Budget<'a> {
    limits: &'a Limits,
    entries: usize,
    total: u64,
}

impl Budget<'_> {
    fn count_entry(&mut self) -> SkillResult<()> {
        self.entries += 1;
        if self.entries > self.limits.max_files {
            return Err(SkillError::LimitExceeded(format!(
                "more than {} entries",
                self.limits.max_files
            )));
        }
        Ok(())
    }

    /// Stream `reader` into a new file at `dest/rel`, enforcing the per-file and total caps as bytes arrive.
    /// `packed` is the compressed size of this entry when it comes from an archive.
    fn write_file(
        &mut self,
        reader: &mut dyn Read,
        dest: &Path,
        rel: &str,
        packed: Option<u64>,
    ) -> SkillResult<u64> {
        let target = dest.join(rel);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| SkillError::io(format!("creating directory for {rel}"), e))?;
        }
        let mut out = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&target)
            .map_err(|e| SkillError::io(format!("creating {rel}"), e))?;
        let mut buf = vec![0u8; 64 * 1024];
        let mut written = 0u64;
        loop {
            let n = reader
                .read(&mut buf)
                .map_err(|e| SkillError::Archive(format!("reading {rel}: {e}")))?;
            if n == 0 {
                break;
            }
            written += n as u64;
            self.total += n as u64;
            if written > self.limits.max_file_bytes {
                return Err(SkillError::LimitExceeded(format!(
                    "{rel} is larger than {} bytes",
                    self.limits.max_file_bytes
                )));
            }
            if self.total > self.limits.max_total_bytes {
                return Err(SkillError::LimitExceeded(format!(
                    "unpacked content is larger than {} bytes",
                    self.limits.max_total_bytes
                )));
            }
            if let Some(packed) = packed
                && written > self.limits.ratio_floor_bytes
                && written
                    > packed
                        .max(1)
                        .saturating_mul(self.limits.max_compression_ratio)
            {
                return Err(SkillError::LimitExceeded(format!(
                    "{rel} expands to more than {} times its compressed size (decompression bomb)",
                    self.limits.max_compression_ratio
                )));
            }
            out.write_all(&buf[..n])
                .map_err(|e| SkillError::io(format!("writing {rel}"), e))?;
        }
        out.flush()
            .map_err(|e| SkillError::io(format!("writing {rel}"), e))?;
        Ok(written)
    }
}

/// Windows and macOS file systems are case-insensitive: two entries differing only in case would overwrite each other.
fn claim(seen: &mut BTreeSet<String>, rel: &str) -> bool {
    seen.insert(rel.to_lowercase())
}

/// Extract a zip archive into the empty directory `dest`.
///
/// Hard failures (nothing usable is left behind; the caller deletes `dest`):
/// unreadable or encrypted archives, unsupported compression, and any limit in
/// [`Limits`]. Per-entry refusals become findings: absolute or escaping paths
/// ("zip slip"), Windows device names and stream syntax, symbolic links, and
/// duplicate paths.
pub fn extract_zip(archive: &Path, dest: &Path, limits: &Limits) -> SkillResult<Ingest> {
    let md = fs::metadata(archive)
        .map_err(|e| SkillError::io(format!("opening archive {}", archive.display()), e))?;
    if !md.is_file() {
        return Err(SkillError::Archive(format!(
            "{} is not a file",
            archive.display()
        )));
    }
    let archive_len = md.len();
    if archive_len > limits.max_archive_bytes {
        return Err(SkillError::LimitExceeded(format!(
            "the archive is larger than {} bytes",
            limits.max_archive_bytes
        )));
    }
    let file = fs::File::open(archive)
        .map_err(|e| SkillError::io(format!("opening archive {}", archive.display()), e))?;
    let mut zip = zip::ZipArchive::new(std::io::BufReader::new(file))
        .map_err(|e| SkillError::Archive(format!("not a readable zip archive: {e}")))?;
    if zip.len() > limits.max_files {
        return Err(SkillError::LimitExceeded(format!(
            "the archive has {} entries; the limit is {}",
            zip.len(),
            limits.max_files
        )));
    }

    let mut ingest = Ingest::default();
    let mut budget = Budget {
        limits,
        entries: 0,
        total: 0,
    };
    let mut seen = BTreeSet::new();
    for index in 0..zip.len() {
        let mut entry = zip
            .by_index(index)
            .map_err(|e| SkillError::Archive(format!("entry {index} cannot be read: {e}")))?;
        budget.count_entry()?;
        let raw_name = match entry.name() {
            Ok(n) => n.into_owned(),
            Err(e) => {
                ingest.findings.push(Finding::new(
                    Severity::High,
                    FindingKind::ArchiveUnsafePath,
                    None,
                    format!("archive entry {index} has a name that cannot be decoded ({e}); it was not extracted"),
                ));
                continue;
            }
        };
        let shown: String = raw_name
            .chars()
            .map(|c| if c.is_control() { '\u{FFFD}' } else { c })
            .take(200)
            .collect();
        if entry.is_symlink() {
            ingest.findings.push(Finding::new(
                Severity::Critical,
                FindingKind::LinkSkipped,
                Some(&shown),
                "the archive contains a symbolic link; links can point outside the package, so it was not extracted",
            ));
            continue;
        }
        // Directory entries end with a separator; validate the name without it.
        let trimmed = if entry.is_dir() {
            raw_name.trim_end_matches(['/', '\\'])
        } else {
            raw_name.as_str()
        };
        let rel = match normalize_relative(trimmed) {
            Ok(rel) => rel,
            Err(reason) => {
                ingest.findings.push(Finding::new(
                    Severity::Critical,
                    FindingKind::ArchiveUnsafePath,
                    Some(&shown),
                    format!("unsafe archive path, not extracted: {reason}"),
                ));
                continue;
            }
        };
        if entry.is_dir() {
            // Directories are created on demand by the files inside them; empty ones carry no content.
            continue;
        }
        if !claim(&mut seen, &rel) {
            ingest.findings.push(Finding::new(
                Severity::High,
                FindingKind::ArchiveUnsafePath,
                Some(&rel),
                "the archive contains this path more than once (possibly differing only in letter case); only the first was extracted",
            ));
            continue;
        }
        if entry.size() > limits.max_file_bytes {
            return Err(SkillError::LimitExceeded(format!(
                "{rel} declares {} bytes; the limit is {}",
                entry.size(),
                limits.max_file_bytes
            )));
        }
        let packed = entry.compressed_size();
        let written = budget.write_file(&mut entry, dest, &rel, Some(packed))?;
        ingest.files_written += 1;
        ingest.bytes_written += written;
        if budget.total > limits.ratio_floor_bytes
            && budget.total
                > archive_len
                    .max(1)
                    .saturating_mul(limits.max_compression_ratio)
        {
            return Err(SkillError::LimitExceeded(format!(
                "the archive expands to more than {} times its size (decompression bomb)",
                limits.max_compression_ratio
            )));
        }
    }
    Ok(ingest)
}

/// Copy a folder into the empty directory `dest` without following links.
///
/// Version-control directories (`.git`, `.hg`, `.svn`) are not copied.
pub fn copy_folder(src: &Path, dest: &Path, limits: &Limits) -> SkillResult<Ingest> {
    let md = fs::symlink_metadata(src)
        .map_err(|e| SkillError::io(format!("opening folder {}", src.display()), e))?;
    if link_kind(&md).is_some() || !md.is_dir() {
        return Err(SkillError::Invalid(format!(
            "{} is not a plain directory",
            src.display()
        )));
    }
    let mut ingest = Ingest::default();
    let mut budget = Budget {
        limits,
        entries: 0,
        total: 0,
    };
    copy_dir(src, "", dest, &mut budget, &mut ingest)?;
    Ok(ingest)
}

fn copy_dir(
    dir: &Path,
    prefix: &str,
    dest: &Path,
    budget: &mut Budget<'_>,
    ingest: &mut Ingest,
) -> SkillResult<()> {
    let shown_dir = if prefix.is_empty() {
        "the folder"
    } else {
        prefix
    };
    let mut entries: Vec<fs::DirEntry> = fs::read_dir(dir)
        .map_err(|e| SkillError::io(format!("listing {shown_dir}"), e))?
        .collect::<Result<_, _>>()
        .map_err(|e| SkillError::io(format!("listing {shown_dir}"), e))?;
    entries.sort_by_key(fs::DirEntry::file_name);
    for entry in entries {
        budget.count_entry()?;
        let os_name = entry.file_name();
        let Some(name) = os_name.to_str() else {
            ingest.findings.push(Finding::new(
                Severity::High,
                FindingKind::SuspiciousFilename,
                Some(&format!("{prefix}/{}", os_name.to_string_lossy())),
                "the file name is not valid Unicode; it was not copied",
            ));
            continue;
        };
        let rel_raw = if prefix.is_empty() {
            name.to_string()
        } else {
            format!("{prefix}/{name}")
        };
        let path = entry.path();
        let md = fs::symlink_metadata(&path)
            .map_err(|e| SkillError::io(format!("inspecting {rel_raw}"), e))?;
        if let Some(kind) = link_kind(&md) {
            ingest.findings.push(Finding::new(
                Severity::High,
                FindingKind::LinkSkipped,
                Some(&rel_raw),
                format!("not copied: {kind}. Links can point outside the package"),
            ));
            continue;
        }
        if md.is_dir() && matches!(name, ".git" | ".hg" | ".svn") {
            ingest.findings.push(Finding::new(
                Severity::Info,
                FindingKind::NotScanned,
                Some(&rel_raw),
                "version-control directory: not part of the package, not copied",
            ));
            continue;
        }
        let rel = match normalize_relative(&rel_raw) {
            Ok(rel) => rel,
            Err(reason) => {
                ingest.findings.push(Finding::new(
                    Severity::High,
                    FindingKind::ArchiveUnsafePath,
                    Some(&rel_raw),
                    format!("unsafe file name, not copied: {reason}"),
                ));
                continue;
            }
        };
        if md.is_dir() {
            copy_dir(&path, &rel, dest, budget, ingest)?;
        } else if md.is_file() {
            let mut file =
                fs::File::open(&path).map_err(|e| SkillError::io(format!("opening {rel}"), e))?;
            let written = budget.write_file(&mut file, dest, &rel, None)?;
            ingest.files_written += 1;
            ingest.bytes_written += written;
        } else {
            ingest.findings.push(Finding::new(
                Severity::High,
                FindingKind::NotScanned,
                Some(&rel),
                "neither a regular file nor a directory; it was not copied",
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "ingest_tests.rs"]
mod tests;
