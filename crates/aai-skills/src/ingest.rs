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
mod tests {
    use super::*;
    use zip::write::SimpleFileOptions;

    fn build_zip(path: &Path, build: impl FnOnce(&mut zip::ZipWriter<fs::File>)) {
        let mut w = zip::ZipWriter::new(fs::File::create(path).unwrap());
        build(&mut w);
        w.finish().unwrap();
    }

    fn add(w: &mut zip::ZipWriter<fs::File>, name: &str, body: &[u8]) {
        w.start_file(
            name,
            SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated),
        )
        .unwrap();
        w.write_all(body).unwrap();
    }

    fn tree(dir: &Path) -> Vec<String> {
        crate::inventory::inventory(dir, &Limits::default())
            .unwrap()
            .into_iter()
            .map(|f| f.path)
            .collect()
    }

    #[test]
    fn extracts_a_normal_archive() {
        let tmp = tempfile::tempdir().unwrap();
        let zip_path = tmp.path().join("ok.zip");
        build_zip(&zip_path, |w| {
            w.add_directory("skill/", SimpleFileOptions::default())
                .unwrap();
            add(
                w,
                "skill/SKILL.md",
                b"---\nname: skill\ndescription: d\n---\nBody\n",
            );
            add(w, "skill/references/a.md", b"reference");
        });
        let dest = tmp.path().join("out");
        fs::create_dir(&dest).unwrap();
        let ingest = extract_zip(&zip_path, &dest, &Limits::default()).unwrap();
        assert!(ingest.findings.is_empty(), "{:?}", ingest.findings);
        assert_eq!(ingest.files_written, 2);
        assert_eq!(tree(&dest), ["skill/SKILL.md", "skill/references/a.md"]);
        assert_eq!(
            fs::read(dest.join("skill/references/a.md")).unwrap(),
            b"reference"
        );
    }

    #[test]
    fn zip_slip_absolute_and_windows_paths_are_not_extracted() {
        let tmp = tempfile::tempdir().unwrap();
        let zip_path = tmp.path().join("evil.zip");
        let evil = [
            "../escape.txt",
            "skill/../../escape2.txt",
            "/abs/escape3.txt",
            "C:/Windows/escape4.txt",
            "..\\escape5.txt",
            "skill/NUL",
            "skill/notes.md:stream",
            "\\\\server\\share\\escape6.txt",
            "skill/trailing./x.md",
        ];
        build_zip(&zip_path, |w| {
            add(w, "skill/SKILL.md", b"ok");
            for name in evil {
                add(w, name, b"evil");
            }
            add(w, "skill/skill.md", b"duplicate by case");
        });
        let root = tmp.path().join("root");
        let dest = root.join("inner").join("out");
        fs::create_dir_all(&dest).unwrap();
        let ingest = extract_zip(&zip_path, &dest, &Limits::default()).unwrap();
        assert_eq!(
            tree(&dest),
            ["skill/SKILL.md"],
            "only the safe entry may be written"
        );
        // Nothing appeared anywhere above the destination.
        assert_eq!(tree(&root), ["inner/out/skill/SKILL.md"]);
        let unsafe_paths = ingest
            .findings
            .iter()
            .filter(|f| f.kind == FindingKind::ArchiveUnsafePath)
            .count();
        assert_eq!(unsafe_paths, evil.len() + 1, "{:#?}", ingest.findings);
        assert!(
            ingest
                .findings
                .iter()
                .filter(|f| f.message.contains("unsafe archive path"))
                .all(|f| f.severity == Severity::Critical)
        );
    }

    #[test]
    fn symlink_entries_are_not_extracted() {
        let tmp = tempfile::tempdir().unwrap();
        let zip_path = tmp.path().join("link.zip");
        build_zip(&zip_path, |w| {
            add(w, "skill/SKILL.md", b"ok");
            w.add_symlink("skill/passwd", "/etc/passwd", SimpleFileOptions::default())
                .unwrap();
            w.add_symlink("skill/up", "../../..", SimpleFileOptions::default())
                .unwrap();
        });
        let dest = tmp.path().join("out");
        fs::create_dir(&dest).unwrap();
        let ingest = extract_zip(&zip_path, &dest, &Limits::default()).unwrap();
        assert_eq!(tree(&dest), ["skill/SKILL.md"]);
        let links: Vec<_> = ingest
            .findings
            .iter()
            .filter(|f| f.kind == FindingKind::LinkSkipped)
            .collect();
        assert_eq!(links.len(), 2);
        assert!(links.iter().all(|f| f.severity == Severity::Critical));
    }

    #[test]
    fn decompression_bomb_is_stopped_by_ratio() {
        let tmp = tempfile::tempdir().unwrap();
        let zip_path = tmp.path().join("bomb.zip");
        // 8 MiB of zeros compresses to a few kilobytes: far beyond 100:1.
        build_zip(&zip_path, |w| {
            add(w, "skill/zeros.bin", &vec![0u8; 8 * 1024 * 1024])
        });
        assert!(fs::metadata(&zip_path).unwrap().len() < 64 * 1024);
        let dest = tmp.path().join("out");
        fs::create_dir(&dest).unwrap();
        let err = extract_zip(&zip_path, &dest, &Limits::default()).unwrap_err();
        assert!(
            matches!(&err, SkillError::LimitExceeded(m) if m.contains("decompression bomb")),
            "{err}"
        );
        // Extraction stopped early: nowhere near the full 8 MiB reached the disk.
        let on_disk = fs::metadata(dest.join("skill/zeros.bin"))
            .map(|m| m.len())
            .unwrap_or(0);
        assert!(
            on_disk < 2 * 1024 * 1024,
            "{on_disk} bytes written before the limit tripped"
        );
    }

    #[test]
    fn total_size_file_size_and_count_limits() {
        let tmp = tempfile::tempdir().unwrap();
        let zip_path = tmp.path().join("big.zip");
        build_zip(&zip_path, |w| {
            for i in 0..10 {
                // Incompressible-ish content so the ratio rule is not what trips.
                let body: Vec<u8> = (0..4096u32)
                    .map(|n| (n.wrapping_mul(2654435761).wrapping_add(i) >> 13) as u8)
                    .collect();
                add(w, &format!("skill/f{i}.bin"), &body);
            }
        });
        let attempt = |limits: Limits| {
            let dest = tempfile::tempdir().unwrap();
            extract_zip(&zip_path, dest.path(), &limits).map(|i| i.files_written)
        };
        assert_eq!(attempt(Limits::default()).unwrap(), 10);
        let e = attempt(Limits {
            max_total_bytes: 10_000,
            ..Limits::default()
        })
        .unwrap_err();
        assert!(
            matches!(&e, SkillError::LimitExceeded(m) if m.contains("unpacked content")),
            "{e}"
        );
        let e = attempt(Limits {
            max_file_bytes: 1000,
            ..Limits::default()
        })
        .unwrap_err();
        assert!(matches!(e, SkillError::LimitExceeded(_)), "{e}");
        let e = attempt(Limits {
            max_files: 5,
            ..Limits::default()
        })
        .unwrap_err();
        assert!(
            matches!(&e, SkillError::LimitExceeded(m) if m.contains("entries")),
            "{e}"
        );
        let e = attempt(Limits {
            max_archive_bytes: 100,
            ..Limits::default()
        })
        .unwrap_err();
        assert!(
            matches!(&e, SkillError::LimitExceeded(m) if m.contains("archive is larger")),
            "{e}"
        );
    }

    #[test]
    fn garbage_is_not_an_archive() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("x.zip");
        fs::write(&path, b"this is not a zip file at all").unwrap();
        let dest = tmp.path().join("out");
        fs::create_dir(&dest).unwrap();
        assert!(matches!(
            extract_zip(&path, &dest, &Limits::default()),
            Err(SkillError::Archive(_))
        ));
    }

    #[test]
    fn copy_folder_skips_vcs_and_enforces_limits() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("src");
        fs::create_dir_all(src.join(".git/objects")).unwrap();
        fs::create_dir_all(src.join("references")).unwrap();
        fs::write(src.join(".git/objects/blob"), "x").unwrap();
        fs::write(src.join("SKILL.md"), "skill").unwrap();
        fs::write(src.join("references/a.md"), "aaaa").unwrap();
        let dest = tmp.path().join("dest");
        fs::create_dir(&dest).unwrap();
        let ingest = copy_folder(&src, &dest, &Limits::default()).unwrap();
        assert_eq!(tree(&dest), ["SKILL.md", "references/a.md"]);
        assert_eq!(ingest.bytes_written, 9);
        assert!(
            ingest
                .findings
                .iter()
                .any(|f| f.file.as_deref() == Some(".git"))
        );

        let dest2 = tmp.path().join("dest2");
        fs::create_dir(&dest2).unwrap();
        let e = copy_folder(
            &src,
            &dest2,
            &Limits {
                max_total_bytes: 6,
                ..Limits::default()
            },
        )
        .unwrap_err();
        assert!(matches!(e, SkillError::LimitExceeded(_)));
    }

    #[cfg(windows)]
    #[test]
    fn copy_folder_does_not_follow_junctions() {
        let tmp = tempfile::tempdir().unwrap();
        let outside = tmp.path().join("outside");
        fs::create_dir(&outside).unwrap();
        fs::write(outside.join("secret.txt"), "secret").unwrap();
        let src = tmp.path().join("src");
        fs::create_dir(&src).unwrap();
        fs::write(src.join("SKILL.md"), "skill").unwrap();
        // `mklink /J` creates a directory junction without needing any privilege.
        let status = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(src.join("link"))
            .arg(&outside)
            .output()
            .expect("cmd is available on Windows");
        assert!(
            status.status.success(),
            "mklink failed: {}",
            String::from_utf8_lossy(&status.stderr)
        );
        let dest = tmp.path().join("dest");
        fs::create_dir(&dest).unwrap();
        let ingest = copy_folder(&src, &dest, &Limits::default()).unwrap();
        assert_eq!(
            tree(&dest),
            ["SKILL.md"],
            "the junction's target must not be copied"
        );
        assert!(
            ingest
                .findings
                .iter()
                .any(|f| f.kind == FindingKind::LinkSkipped && f.file.as_deref() == Some("link"))
        );
    }
}
