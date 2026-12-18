//! Writing a backup archive.
//!
//! Layout of the file, outermost first:
//!
//! ```text
//! [ age v1 passphrase encryption ]      only when a passphrase is given
//!   gzip (fixed 10-byte header)
//!     tar
//!       db/americanai.db                the consistent database copy
//!       roots/<root>/<relative path>    data-root files, sorted
//!       manifest.json                   see `Manifest`
//!       manifest.sha256                 hex SHA-256 of manifest.json
//! ```
//!
//! Everything is streamed: memory use is bounded by the block size plus the
//! manifest (one small record per file), whatever the size of the data. The
//! archive is written under a `.partial` name, fsynced, and only then renamed
//! to its final name, so a file with the final name is always complete; a
//! failed or cancelled run removes the partial file.

use chrono::{DateTime, Utc};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{self, BufWriter, Read, Write};
use std::path::{Path, PathBuf};

use crate::control::{Control, Phase, Progress};
use crate::crypto::{Passphrase, encrypting_writer};
use crate::error::{BackupError, BackupResult};
use crate::fsutil::{
    IO_BUF, RemoveOnDrop, exists, finish_hex, sha256_hex, sibling_with_suffix, sync_dir,
};
use crate::layout::DataRoot;
use crate::manifest::{
    ARCHIVE_FORMAT, ARCHIVE_FORMAT_VERSION, BackupKind, FileEntry, Manifest, MigrationRecord,
    RootManifest, SkippedEntry,
};
use crate::paths::{
    DB_ENTRY, ExcludeSet, INTERNAL_DIR_NAMES, MANIFEST_DIGEST_ENTRY, MANIFEST_ENTRY,
    entry_path_problem, root_entry_path,
};
use crate::secrets::SecretReference;

/// The exact gzip header this crate writes and requires when reading: no
/// flags, zero timestamp, no extra flags, "unknown" operating system. The
/// gzip checksum does not cover its own header, so pinning these bytes is
/// what makes every byte of an unencrypted archive integrity-checked.
pub(crate) const GZIP_HEADER: [u8; 10] =
    [0x1f, 0x8b, 0x08, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xff];
/// Compression level. Must stay strictly between "fastest" and "best", which
/// set a header flag.
const GZIP_LEVEL: u32 = 3;
/// Suffix of an archive that is still being written.
pub(crate) const PARTIAL_SUFFIX: &str = ".partial";
/// Files up to this size are read completely before their tar header is
/// written, so their recorded size is always exact.
const SMALL_FILE_BYTES: u64 = 1024 * 1024;

pub(crate) struct ArchiveInput<'a> {
    /// Final path of the archive. Must not exist.
    pub dest: &'a Path,
    pub backup_id: &'a str,
    pub kind: BackupKind,
    pub created_at: DateTime<Utc>,
    pub app_version: &'a str,
    /// The consistent database copy (a closed, single-file database).
    pub db_copy: &'a Path,
    pub schema: Vec<MigrationRecord>,
    pub row_counts: BTreeMap<String, i64>,
    pub secret_refs: Vec<SecretReference>,
    pub roots: &'a [DataRoot],
    pub passphrase: Option<&'a Passphrase>,
    /// Fail instead of skipping when a file cannot be read or changes while being read.
    pub strict_files: bool,
}

pub(crate) struct ArchiveOutput {
    pub manifest: Manifest,
    pub archive_sha256: String,
    pub archive_size: u64,
}

struct PlannedFile {
    source: PathBuf,
    entry: String,
    size: u64,
}

#[derive(Default)]
struct RootScan {
    files: Vec<PlannedFile>,
    empty_dirs: Vec<String>,
    excluded: Vec<SkippedEntry>,
    skipped: Vec<SkippedEntry>,
}

/// Counts and hashes what passes through to the file.
struct HashingWriter<W> {
    inner: W,
    hasher: Sha256,
    written: u64,
}

impl<W: Write> Write for HashingWriter<W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let n = self.inner.write(buf)?;
        self.hasher.update(&buf[..n]);
        self.written += n as u64;
        Ok(n)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

type FileSink = HashingWriter<BufWriter<File>>;

enum Sink {
    Plain(FileSink),
    Encrypted(Box<age::stream::StreamWriter<FileSink>>),
}

impl Sink {
    fn finish(self) -> io::Result<FileSink> {
        match self {
            Self::Plain(w) => Ok(w),
            Self::Encrypted(w) => w.finish(),
        }
    }
}

impl Write for Sink {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        match self {
            Self::Plain(w) => w.write(buf),
            Self::Encrypted(w) => w.write(buf),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        match self {
            Self::Plain(w) => w.flush(),
            Self::Encrypted(w) => w.flush(),
        }
    }
}

/// Feeds a source file to the tar writer: yields exactly `expected` bytes
/// (zero-padding and flagging `short` if the file shrank), hashes them,
/// reports progress and honours cancellation.
struct EntryReader<'a, R> {
    inner: R,
    expected: u64,
    delivered: u64,
    short: bool,
    hasher: Sha256,
    progress: &'a mut ProgressState,
    control: &'a Control,
}

impl<R: Read> Read for EntryReader<'_, R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.control.cancel.is_cancelled() {
            return Err(io::Error::other("cancelled"));
        }
        let remaining = self.expected - self.delivered;
        if remaining == 0 || buf.is_empty() {
            return Ok(0);
        }
        let want = usize::try_from(remaining)
            .unwrap_or(usize::MAX)
            .min(buf.len());
        let n = if self.short {
            0
        } else {
            loop {
                match self.inner.read(&mut buf[..want]) {
                    Ok(n) => break n,
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                    Err(e) => return Err(e),
                }
            }
        };
        let n = if n == 0 {
            self.short = true;
            buf[..want].fill(0);
            want
        } else {
            n
        };
        self.hasher.update(&buf[..n]);
        self.delivered += n as u64;
        self.progress.advance(n as u64, self.control);
        Ok(n)
    }
}

struct ProgressState {
    bytes_done: u64,
    bytes_total: u64,
    files_done: u64,
    files_total: u64,
    current: Option<String>,
    last_reported: u64,
}

impl ProgressState {
    const STEP: u64 = 4 * 1024 * 1024;

    fn advance(&mut self, bytes: u64, control: &Control) {
        self.bytes_done += bytes;
        if self.bytes_done - self.last_reported >= Self::STEP {
            self.report(control);
        }
    }

    fn report(&mut self, control: &Control) {
        self.last_reported = self.bytes_done;
        control.report(Progress {
            phase: Phase::WriteArchive,
            bytes_done: self.bytes_done,
            bytes_total: Some(self.bytes_total.max(self.bytes_done)),
            files_done: self.files_done,
            files_total: Some(self.files_total),
            current: self.current.clone(),
        });
    }
}

/// Write the archive described by `input`. On any error (including
/// cancellation) no file with the final name exists and the partial file is
/// removed.
pub(crate) fn write_archive(
    input: ArchiveInput<'_>,
    control: &Control,
) -> BackupResult<ArchiveOutput> {
    let dest = input.dest;
    let parent = dest.parent().ok_or_else(|| {
        BackupError::Invalid(format!("{} has no parent directory", dest.display()))
    })?;
    if exists(dest) {
        return Err(BackupError::Invalid(format!(
            "{} already exists",
            dest.display()
        )));
    }
    fs::create_dir_all(parent).map_err(|e| BackupError::io_at("create directory", parent, e))?;

    control.report(Progress::phase(Phase::ScanFiles));
    let mut scans = Vec::with_capacity(input.roots.len());
    for root in input.roots {
        control.check()?;
        scans.push(scan_root(root, control)?);
    }
    let db_size = fs::metadata(input.db_copy)
        .map_err(|e| BackupError::io_at("inspect", input.db_copy, e))?
        .len();

    let partial_path = sibling_with_suffix(dest, PARTIAL_SUFFIX);
    if exists(&partial_path) {
        return Err(BackupError::Invalid(format!(
            "{} already exists; another backup to this name is in progress",
            partial_path.display()
        )));
    }
    let file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&partial_path)
        .map_err(|e| BackupError::io_at("create", &partial_path, e))?;
    let mut partial = RemoveOnDrop::file(partial_path);

    let cancelled_or = |control: &Control, context: &str, e: io::Error| -> BackupError {
        if control.cancel.is_cancelled() {
            BackupError::Cancelled
        } else {
            BackupError::io(context.to_string(), e)
        }
    };

    let file_sink = HashingWriter {
        inner: BufWriter::with_capacity(IO_BUF, file),
        hasher: Sha256::new(),
        written: 0,
    };
    let sink = match input.passphrase {
        Some(p) => Sink::Encrypted(Box::new(encrypting_writer(file_sink, p)?)),
        None => Sink::Plain(file_sink),
    };
    let gz = flate2::GzBuilder::new()
        .mtime(0)
        .operating_system(GZIP_HEADER[9])
        .write(sink, flate2::Compression::new(GZIP_LEVEL));
    let mut tar = tar::Builder::new(gz);

    let mut progress = ProgressState {
        bytes_done: 0,
        bytes_total: db_size
            + scans
                .iter()
                .flat_map(|s| s.files.iter())
                .map(|f| f.size)
                .sum::<u64>(),
        files_done: 0,
        files_total: 1 + scans.iter().map(|s| s.files.len() as u64).sum::<u64>(),
        current: Some(DB_ENTRY.to_string()),
        last_reported: 0,
    };
    progress.report(control);

    // 1. The database copy. It is a private, closed file: any short read is an error.
    let database = {
        let source =
            File::open(input.db_copy).map_err(|e| BackupError::io_at("open", input.db_copy, e))?;
        let (entry, short) = append_stream(
            &mut tar,
            DB_ENTRY,
            source,
            db_size,
            None,
            &mut progress,
            control,
        )
        .map_err(|e| cancelled_or(control, "write database to archive", e))?;
        if short {
            return Err(BackupError::Internal(
                "the database snapshot changed while it was being archived".into(),
            ));
        }
        entry
    };
    progress.files_done += 1;

    // 2. Data roots.
    let mut files = Vec::new();
    let mut roots = Vec::with_capacity(input.roots.len());
    let mut empty_dirs = Vec::new();
    let mut excluded = Vec::new();
    let mut skipped = Vec::new();
    let mut discarded_entries = Vec::new();
    for (root, scan) in input.roots.iter().zip(scans) {
        let present = root.path.is_dir();
        let mut file_count = 0u64;
        let mut total_bytes = 0u64;
        empty_dirs.extend(scan.empty_dirs);
        excluded.extend(scan.excluded);
        skipped.extend(scan.skipped);
        for planned in scan.files {
            control.check()?;
            progress.current = Some(planned.entry.clone());
            match append_file(&mut tar, &planned, &mut progress, control) {
                Ok(Appended::Complete(entry)) => {
                    file_count += 1;
                    total_bytes += entry.size;
                    files.push(entry);
                }
                Ok(Appended::Short) => {
                    if input.strict_files {
                        return Err(BackupError::SourceChanged {
                            path: planned.source,
                        });
                    }
                    skipped.push(SkippedEntry {
                        path: planned.entry.clone(),
                        reason: "changed while it was being read".into(),
                    });
                    discarded_entries.push(planned.entry);
                }
                Ok(Appended::Unreadable(e)) => {
                    if input.strict_files {
                        return Err(BackupError::io_at("read", &planned.source, e));
                    }
                    skipped.push(SkippedEntry {
                        path: planned.entry,
                        reason: format!("could not be read: {e}"),
                    });
                }
                Err(e) => return Err(cancelled_or(control, "write archive", e)),
            }
            progress.files_done += 1;
        }
        roots.push(RootManifest {
            name: root.name.clone(),
            present,
            exclude: root.exclude.clone(),
            file_count,
            total_bytes,
        });
    }

    // 3. Manifest and its digest, last.
    let total_bytes = database.size + files.iter().map(|f| f.size).sum::<u64>();
    let manifest = Manifest {
        format: ARCHIVE_FORMAT.to_string(),
        format_version: ARCHIVE_FORMAT_VERSION,
        backup_id: input.backup_id.to_string(),
        kind: input.kind,
        app_version: input.app_version.to_string(),
        created_at: input.created_at,
        encrypted: input.passphrase.is_some(),
        schema: input.schema,
        database,
        row_counts: input.row_counts,
        roots,
        files,
        empty_dirs,
        excluded,
        skipped,
        discarded_entries,
        total_bytes,
        secret_refs: input.secret_refs,
    };
    manifest
        .validate()
        .map_err(|e| BackupError::Internal(format!("produced an invalid manifest: {e}")))?;
    let manifest_bytes = serde_json::to_vec_pretty(&manifest)?;
    let digest = format!("{}\n", sha256_hex(&manifest_bytes));
    append_bytes(&mut tar, MANIFEST_ENTRY, &manifest_bytes)
        .map_err(|e| cancelled_or(control, "write manifest", e))?;
    append_bytes(&mut tar, MANIFEST_DIGEST_ENTRY, digest.as_bytes())
        .map_err(|e| cancelled_or(control, "write manifest digest", e))?;

    // 4. Close every layer, make the bytes durable, then publish under the final name.
    control.report(Progress::phase(Phase::Finalize));
    let finish = |e: io::Error| BackupError::io("finish archive", e);
    let gz = tar.into_inner().map_err(finish)?;
    let sink = gz.finish().map_err(finish)?;
    let file_sink = sink.finish().map_err(finish)?;
    let archive_sha256 = finish_hex(file_sink.hasher);
    let archive_size = file_sink.written;
    let file = file_sink
        .inner
        .into_inner()
        .map_err(|e| finish(e.into_error()))?;
    file.sync_all().map_err(finish)?;
    drop(file);

    control.check()?;
    if exists(dest) {
        return Err(BackupError::Invalid(format!(
            "{} already exists",
            dest.display()
        )));
    }
    fs::rename(partial.path(), dest).map_err(|e| BackupError::io_at("publish", dest, e))?;
    partial.disarm();
    sync_dir(parent).map_err(|e| BackupError::io_at("sync directory", parent, e))?;

    Ok(ArchiveOutput {
        manifest,
        archive_sha256,
        archive_size,
    })
}

enum Appended {
    Complete(FileEntry),
    /// The entry was written but is incomplete; it must be ignored by readers.
    Short,
    /// Nothing was written.
    Unreadable(io::Error),
}

fn append_file<W: Write>(
    tar: &mut tar::Builder<W>,
    planned: &PlannedFile,
    progress: &mut ProgressState,
    control: &Control,
) -> io::Result<Appended> {
    let mut source = match File::open(&planned.source) {
        Ok(f) => f,
        Err(e) => return Ok(Appended::Unreadable(e)),
    };
    let meta = match source.metadata() {
        Ok(m) => m,
        Err(e) => return Ok(Appended::Unreadable(e)),
    };
    let modified = meta.modified().ok().map(DateTime::<Utc>::from);
    let size = meta.len();
    if size <= SMALL_FILE_BYTES {
        // Small files are read whole first, so the header's size is exactly what was read.
        let mut data = Vec::with_capacity(size as usize);
        if let Err(e) = (&mut source)
            .take(SMALL_FILE_BYTES + 1)
            .read_to_end(&mut data)
        {
            return Ok(Appended::Unreadable(e));
        }
        // (If it grew past the threshold meanwhile, the prefix read is what gets archived,
        // exactly as for any file that is appended to during a backup.)
        let len = data.len() as u64;
        let (entry, _) = append_stream(
            tar,
            &planned.entry,
            data.as_slice(),
            len,
            modified,
            progress,
            control,
        )?;
        return Ok(Appended::Complete(entry));
    }
    let (entry, short) = append_stream(
        tar,
        &planned.entry,
        source,
        size,
        modified,
        progress,
        control,
    )?;
    Ok(if short {
        Appended::Short
    } else {
        Appended::Complete(entry)
    })
}

/// Append one regular-file entry of exactly `size` bytes. Returns the
/// manifest record and whether the source ran short (zero-padded).
fn append_stream<W: Write, R: Read>(
    tar: &mut tar::Builder<W>,
    entry: &str,
    source: R,
    size: u64,
    modified: Option<DateTime<Utc>>,
    progress: &mut ProgressState,
    control: &Control,
) -> io::Result<(FileEntry, bool)> {
    let mut header = tar::Header::new_gnu();
    header.set_entry_type(tar::EntryType::Regular);
    header.set_size(size);
    header.set_mode(0o644);
    header.set_mtime(modified.map(|m| m.timestamp().max(0) as u64).unwrap_or(0));
    let mut reader = EntryReader {
        inner: source,
        expected: size,
        delivered: 0,
        short: false,
        hasher: Sha256::new(),
        progress,
        control,
    };
    tar.append_data(&mut header, entry, &mut reader)?;
    if reader.delivered != size {
        return Err(io::Error::other(format!(
            "internal error: wrote {} of {size} bytes for {entry}",
            reader.delivered
        )));
    }
    let short = reader.short;
    Ok((
        FileEntry {
            path: entry.to_string(),
            size,
            sha256: finish_hex(reader.hasher),
            modified,
        },
        short,
    ))
}

fn append_bytes<W: Write>(tar: &mut tar::Builder<W>, entry: &str, bytes: &[u8]) -> io::Result<()> {
    let mut header = tar::Header::new_gnu();
    header.set_entry_type(tar::EntryType::Regular);
    header.set_size(bytes.len() as u64);
    header.set_mode(0o644);
    header.set_mtime(0);
    tar.append_data(&mut header, entry, bytes)
}

/// List the files of a data root in a stable order, applying exclusions.
/// Links are never followed: a link inside a workspace must not be able to
/// pull files from elsewhere on the machine into a backup.
fn scan_root(root: &DataRoot, control: &Control) -> BackupResult<RootScan> {
    let mut scan = RootScan::default();
    let exclude = ExcludeSet::new(&root.exclude)?;
    match fs::symlink_metadata(&root.path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(scan),
        Err(e) => return Err(BackupError::io_at("inspect", &root.path, e)),
        Ok(meta) if meta.file_type().is_symlink() || !meta.is_dir() => {
            return Err(BackupError::Invalid(format!(
                "data root {:?} ({}) is not a directory",
                root.name,
                root.path.display()
            )));
        }
        Ok(_) => {}
    }

    // (directory, path relative to the root with '/' separators; "" for the root itself)
    let mut stack: Vec<(PathBuf, String)> = vec![(root.path.clone(), String::new())];
    while let Some((dir, rel_dir)) = stack.pop() {
        control.check()?;
        let mut entries = Vec::new();
        for entry in fs::read_dir(&dir).map_err(|e| BackupError::io_at("list", &dir, e))? {
            entries.push(entry.map_err(|e| BackupError::io_at("list", &dir, e))?);
        }
        entries.sort_by_key(|e| e.file_name());

        let mut kept_children = 0usize;
        let mut subdirs = Vec::new();
        for entry in entries {
            let path = entry.path();
            let name = entry.file_name();
            let lossy = name.to_string_lossy().into_owned();
            let rel = if rel_dir.is_empty() {
                lossy.clone()
            } else {
                format!("{rel_dir}/{lossy}")
            };
            let archive_path = root_entry_path(&root.name, &rel);
            let Some(name) = name.to_str() else {
                scan.skipped.push(SkippedEntry {
                    path: archive_path,
                    reason: "name is not valid Unicode".into(),
                });
                continue;
            };
            if INTERNAL_DIR_NAMES.contains(&name) {
                continue;
            }
            let meta = match fs::symlink_metadata(&path) {
                Ok(m) => m,
                Err(e) => {
                    scan.skipped.push(SkippedEntry {
                        path: archive_path,
                        reason: format!("could not be inspected: {e}"),
                    });
                    continue;
                }
            };
            let file_type = meta.file_type();
            if file_type.is_symlink() {
                scan.skipped.push(SkippedEntry {
                    path: archive_path,
                    reason: "symbolic link or junction (not followed)".into(),
                });
                continue;
            }
            let is_dir = file_type.is_dir();
            if let Some(pattern) = exclude.matching_pattern(&rel, is_dir) {
                scan.excluded.push(SkippedEntry {
                    path: archive_path,
                    reason: format!("excluded by pattern {pattern:?}"),
                });
                continue;
            }
            if let Some(problem) = entry_path_problem(&archive_path) {
                scan.skipped.push(SkippedEntry {
                    path: archive_path,
                    reason: format!("name cannot be archived: {problem}"),
                });
                continue;
            }
            if is_dir {
                kept_children += 1;
                subdirs.push((path, rel));
            } else if file_type.is_file() {
                kept_children += 1;
                scan.files.push(PlannedFile {
                    source: path,
                    entry: archive_path,
                    size: meta.len(),
                });
            } else {
                scan.skipped.push(SkippedEntry {
                    path: archive_path,
                    reason: "not a regular file".into(),
                });
            }
        }
        if kept_children == 0 && !rel_dir.is_empty() {
            scan.empty_dirs.push(root_entry_path(&root.name, &rel_dir));
        }
        stack.extend(subdirs);
    }
    scan.files.sort_by(|a, b| a.entry.cmp(&b.entry));
    scan.empty_dirs.sort();
    Ok(scan)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gzip_writer_emits_exactly_the_pinned_header() {
        let mut gz = flate2::GzBuilder::new()
            .mtime(0)
            .operating_system(GZIP_HEADER[9])
            .write(Vec::new(), flate2::Compression::new(GZIP_LEVEL));
        gz.write_all(b"hello").unwrap();
        let bytes = gz.finish().unwrap();
        assert_eq!(
            &bytes[..10],
            &GZIP_HEADER,
            "the reader pins this header; a change here is an archive format change"
        );
    }

    #[test]
    fn entry_reader_pads_a_source_that_ran_short() {
        let control = Control::new();
        let mut progress = ProgressState {
            bytes_done: 0,
            bytes_total: 10,
            files_done: 0,
            files_total: 1,
            current: None,
            last_reported: 0,
        };
        let mut r = EntryReader {
            inner: &b"abc"[..],
            expected: 10,
            delivered: 0,
            short: false,
            hasher: Sha256::new(),
            progress: &mut progress,
            control: &control,
        };
        let mut out = Vec::new();
        r.read_to_end(&mut out).unwrap();
        assert_eq!(out, b"abc\0\0\0\0\0\0\0");
        assert!(r.short);
    }

    #[test]
    fn entry_reader_never_yields_more_than_the_recorded_size() {
        let control = Control::new();
        let mut progress = ProgressState {
            bytes_done: 0,
            bytes_total: 4,
            files_done: 0,
            files_total: 1,
            current: None,
            last_reported: 0,
        };
        let mut r = EntryReader {
            inner: &b"abcdefgh"[..],
            expected: 4,
            delivered: 0,
            short: false,
            hasher: Sha256::new(),
            progress: &mut progress,
            control: &control,
        };
        let mut out = Vec::new();
        r.read_to_end(&mut out).unwrap();
        assert_eq!(out, b"abcd");
        assert!(!r.short);
    }

    #[test]
    fn scan_applies_exclusions_and_records_what_it_left_out() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("ws");
        fs::create_dir_all(root.join("proj/src")).unwrap();
        fs::create_dir_all(root.join("proj/target/debug")).unwrap();
        fs::create_dir_all(root.join("proj/empty")).unwrap();
        fs::create_dir_all(root.join(".aai-restore/x")).unwrap();
        fs::write(root.join("proj/src/main.rs"), b"fn main() {}").unwrap();
        fs::write(root.join("proj/target/debug/big.bin"), vec![0u8; 100]).unwrap();
        fs::write(root.join("proj/notes.tmp"), b"x").unwrap();
        fs::write(root.join(".aai-restore/x/staged"), b"x").unwrap();
        fs::write(root.join("top.txt"), b"top").unwrap();

        let data_root = DataRoot::new("workspaces", &root).exclude(["target", "*.tmp"]);
        let scan = scan_root(&data_root, &Control::new()).unwrap();
        let entries: Vec<&str> = scan.files.iter().map(|f| f.entry.as_str()).collect();
        assert_eq!(
            entries,
            vec![
                "roots/workspaces/proj/src/main.rs",
                "roots/workspaces/top.txt"
            ]
        );
        assert_eq!(scan.empty_dirs, vec!["roots/workspaces/proj/empty"]);
        let excluded: Vec<&str> = scan.excluded.iter().map(|e| e.path.as_str()).collect();
        assert_eq!(excluded.len(), 2);
        assert!(excluded.contains(&"roots/workspaces/proj/target"));
        assert!(excluded.contains(&"roots/workspaces/proj/notes.tmp"));
        assert!(scan.skipped.is_empty());
    }

    #[test]
    fn a_missing_root_scans_as_empty_and_a_file_root_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let scan = scan_root(
            &DataRoot::new("gone", dir.path().join("nope")),
            &Control::new(),
        )
        .unwrap();
        assert!(scan.files.is_empty());
        let file = dir.path().join("file");
        fs::write(&file, b"x").unwrap();
        assert!(matches!(
            scan_root(&DataRoot::new("f", &file), &Control::new()),
            Err(BackupError::Invalid(_))
        ));
    }
}
