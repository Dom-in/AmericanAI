//! Reading a backup archive: structure checks, hashing and (optionally)
//! extraction, in one streaming pass.
//!
//! Nothing read from an archive is trusted. Entry names are validated before
//! any path is built from them; only regular-file entries are accepted (no
//! links, directories, devices or sparse files); total size, per-file size and
//! entry count are capped; and every byte is covered by a check - the pinned
//! gzip header, the gzip checksum, per-file SHA-256 against the manifest, and
//! the manifest's own SHA-256 (plus, for encrypted archives, age's
//! authenticated encryption underneath all of it).

use sha2::{Digest, Sha256};
use std::cell::RefCell;
use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, Cursor, Read, Write};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use crate::archive_write::GZIP_HEADER;
use crate::control::{Control, Phase, Progress};
use crate::crypto::{AGE_MAGIC, Passphrase, decrypting_reader};
use crate::error::{BackupError, BackupResult};
use crate::fsutil::{IO_BUF, finish_hex, remove_file_if_exists};
use crate::manifest::{MAX_MANIFEST_BYTES, Manifest};
use crate::paths::{DB_ENTRY, EntryKind, MANIFEST_ENTRY, classify_entry};

/// Caps applied while reading an archive, before its manifest can be trusted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// Maximum total decompressed size of the archive.
    pub max_total_bytes: u64,
    /// Maximum size of a single entry.
    pub max_file_bytes: u64,
    /// Maximum number of entries.
    pub max_entries: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_total_bytes: 1 << 40,
            max_file_bytes: 1 << 40,
            max_entries: 5_000_000,
        }
    }
}

/// Decides where an entry's bytes go: `Some(path)` to write them to a new
/// file, `None` to only hash them.
pub(crate) type Route<'a> = dyn FnMut(&EntryKind) -> BackupResult<Option<PathBuf>> + 'a;

#[derive(Debug)]
pub(crate) struct ReadOutcome {
    pub manifest: Manifest,
    pub archive_sha256: String,
    pub archive_size: u64,
    pub encrypted: bool,
    /// Entries (database and files) whose hash matched the manifest.
    pub files_verified: u64,
    pub bytes_verified: u64,
}

/// First failure seen by each layer of the read pipeline. The tar reader
/// wraps and rewrites I/O errors, so the layers record what really happened.
#[derive(Default)]
struct Faults {
    file: Option<String>,
    decrypt: Option<(io::ErrorKind, String)>,
    gzip: Option<(io::ErrorKind, String)>,
    limit: Option<String>,
}

type SharedFaults = Rc<RefCell<Faults>>;

/// The archive file: hashed and counted as it is read.
struct TrackedFile {
    file: File,
    state: Rc<RefCell<(Sha256, u64)>>,
    faults: SharedFaults,
}

impl Read for TrackedFile {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match self.file.read(buf) {
            Ok(n) => {
                let mut state = self.state.borrow_mut();
                state.0.update(&buf[..n]);
                state.1 += n as u64;
                Ok(n)
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => Err(e),
            Err(e) => {
                self.faults
                    .borrow_mut()
                    .file
                    .get_or_insert_with(|| e.to_string());
                Err(e)
            }
        }
    }
}

#[derive(Clone, Copy)]
enum Layer {
    Decrypt,
    Gzip,
}

/// Records the first error a layer produces.
struct FaultTag<R> {
    inner: R,
    layer: Layer,
    faults: SharedFaults,
}

impl<R: Read> Read for FaultTag<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match self.inner.read(buf) {
            Ok(n) => Ok(n),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => Err(e),
            Err(e) => {
                let mut faults = self.faults.borrow_mut();
                let slot = match self.layer {
                    Layer::Decrypt => &mut faults.decrypt,
                    Layer::Gzip => &mut faults.gzip,
                };
                slot.get_or_insert_with(|| (e.kind(), e.to_string()));
                Err(e)
            }
        }
    }
}

/// Caps the decompressed size and honours cancellation.
struct Guarded<'a, R> {
    inner: R,
    read: u64,
    max: u64,
    faults: SharedFaults,
    control: &'a Control,
}

impl<R: Read> Read for Guarded<'_, R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.control.cancel.is_cancelled() {
            return Err(io::Error::other("cancelled"));
        }
        let n = self.inner.read(buf)?;
        self.read += n as u64;
        if self.read > self.max {
            let message = format!("decompressed size exceeds the limit of {} bytes", self.max);
            self.faults
                .borrow_mut()
                .limit
                .get_or_insert_with(|| message.clone());
            return Err(io::Error::other(message));
        }
        Ok(n)
    }
}

struct ErrorMapper<'a> {
    faults: SharedFaults,
    control: &'a Control,
}

impl ErrorMapper<'_> {
    /// Turn an I/O error from anywhere in the pipeline into the specific
    /// error of the layer that caused it.
    fn map(&self, e: io::Error) -> BackupError {
        if self.control.cancel.is_cancelled() {
            return BackupError::Cancelled;
        }
        let faults = self.faults.borrow();
        if let Some(message) = &faults.limit {
            return BackupError::LimitExceeded(message.clone());
        }
        if let Some(message) = &faults.file {
            return BackupError::Io {
                context: "read archive".into(),
                source: io::Error::other(message.clone()),
            };
        }
        if let Some((kind, message)) = &faults.decrypt {
            return if *kind == io::ErrorKind::UnexpectedEof {
                BackupError::Truncated(message.clone())
            } else {
                BackupError::Tampered(message.clone())
            };
        }
        if let Some((kind, message)) = &faults.gzip {
            return if *kind == io::ErrorKind::UnexpectedEof {
                BackupError::Truncated("the compressed stream ends early".into())
            } else {
                BackupError::Corrupt(format!("compressed stream: {message}"))
            };
        }
        if e.kind() == io::ErrorKind::UnexpectedEof {
            BackupError::Truncated(e.to_string())
        } else {
            BackupError::Corrupt(e.to_string())
        }
    }
}

/// Read `path` completely. Every database/file entry is passed to `route`;
/// routed entries are written to new files (never overwriting) and fsynced.
/// Returns only if the archive is structurally sound and every hash matches;
/// otherwise the routed files written so far are the caller's to discard.
pub(crate) fn read_archive(
    path: &Path,
    passphrase: Option<&Passphrase>,
    limits: &Limits,
    route: &mut Route<'_>,
    phase: Phase,
    control: &Control,
) -> BackupResult<ReadOutcome> {
    let file = File::open(path).map_err(|e| BackupError::io_at("open", path, e))?;
    let archive_size = file
        .metadata()
        .map_err(|e| BackupError::io_at("inspect", path, e))?
        .len();
    let faults: SharedFaults = Rc::default();
    let state = Rc::new(RefCell::new((Sha256::new(), 0u64)));
    let mapper = ErrorMapper {
        faults: faults.clone(),
        control,
    };
    let mut raw = BufReader::with_capacity(
        IO_BUF,
        TrackedFile {
            file,
            state: state.clone(),
            faults: faults.clone(),
        },
    );

    // What kind of file is this?
    let head = raw
        .fill_buf()
        .map_err(|e| BackupError::io_at("read", path, e))?;
    if head.is_empty() {
        return Err(BackupError::Truncated("the file is empty".into()));
    }
    let encrypted = if head.starts_with(AGE_MAGIC)
        || (head.len() < AGE_MAGIC.len() && AGE_MAGIC.starts_with(head))
    {
        true
    } else if head.starts_with(&GZIP_HEADER[..2])
        || (head.len() < 2 && GZIP_HEADER.starts_with(head))
    {
        false
    } else {
        return Err(BackupError::NotAnArchive(
            "the file is neither a gzip stream nor an age-encrypted file".into(),
        ));
    };

    let mut compressed: Box<dyn Read> = if encrypted {
        let passphrase = passphrase.ok_or(BackupError::PassphraseRequired)?;
        let reader = decrypting_reader(raw, passphrase)?;
        Box::new(FaultTag {
            inner: reader,
            layer: Layer::Decrypt,
            faults: faults.clone(),
        })
    } else {
        Box::new(raw)
    };

    let mut header = [0u8; GZIP_HEADER.len()];
    compressed
        .read_exact(&mut header)
        .map_err(|e| mapper.map(e))?;
    if header[..3] != GZIP_HEADER[..3] {
        return Err(if encrypted {
            BackupError::NotAnArchive("the decrypted content is not a backup archive".into())
        } else {
            BackupError::Corrupt("the compression header is damaged".into())
        });
    }
    if header != GZIP_HEADER {
        return Err(BackupError::Corrupt("unexpected compression header".into()));
    }
    let rejoined: Box<dyn BufRead> = Box::new(BufReader::with_capacity(
        IO_BUF,
        Cursor::new(header).chain(compressed),
    ));
    let gz = flate2::bufread::GzDecoder::new(rejoined);
    let guarded = Guarded {
        inner: FaultTag {
            inner: gz,
            layer: Layer::Gzip,
            faults: faults.clone(),
        },
        read: 0,
        max: limits.max_total_bytes,
        faults: faults.clone(),
        control,
    };
    let mut archive = tar::Archive::new(guarded);

    let mut seen: HashMap<String, Seen> = HashMap::new();
    let mut manifest_bytes: Option<Vec<u8>> = None;
    let mut digest_checked = false;
    let mut entries_read = 0u64;
    let mut bytes_done = 0u64;
    let mut buf = vec![0u8; IO_BUF];

    {
        let entries = archive.entries().map_err(|e| mapper.map(e))?;
        for entry in entries {
            let mut entry = entry.map_err(|e| mapper.map(e))?;
            control.check()?;
            if digest_checked {
                return Err(BackupError::Corrupt(
                    "entries follow the manifest digest".into(),
                ));
            }
            entries_read += 1;
            if entries_read > limits.max_entries {
                return Err(BackupError::LimitExceeded(format!(
                    "more than {} entries",
                    limits.max_entries
                )));
            }
            let name = {
                let bytes = entry.path_bytes();
                match std::str::from_utf8(&bytes) {
                    Ok(s) => s.to_string(),
                    Err(_) => {
                        return Err(BackupError::UnsafeEntry {
                            entry: String::from_utf8_lossy(&bytes).chars().take(200).collect(),
                            reason: "name is not valid UTF-8".into(),
                        });
                    }
                }
            };
            let entry_type = entry.header().entry_type();
            if entry_type != tar::EntryType::Regular {
                return Err(BackupError::UnsafeEntry {
                    entry: name.chars().take(200).collect(),
                    reason: format!(
                        "entry type {entry_type:?} is not allowed (only regular files are)"
                    ),
                });
            }
            let kind = classify_entry(&name)?;
            let size = entry.size();
            if manifest_bytes.is_some() && kind != EntryKind::ManifestDigest {
                return Err(BackupError::Corrupt(format!("{name} follows the manifest")));
            }
            match kind {
                EntryKind::Manifest => {
                    if size > MAX_MANIFEST_BYTES.min(limits.max_file_bytes) {
                        return Err(BackupError::LimitExceeded(format!(
                            "the manifest is {size} bytes"
                        )));
                    }
                    let mut bytes = Vec::new();
                    entry.read_to_end(&mut bytes).map_err(|e| mapper.map(e))?;
                    manifest_bytes = Some(bytes);
                }
                EntryKind::ManifestDigest => {
                    let Some(manifest) = &manifest_bytes else {
                        return Err(BackupError::Corrupt(
                            "the manifest digest precedes the manifest".into(),
                        ));
                    };
                    if size > 256 {
                        return Err(BackupError::Corrupt(
                            "the manifest digest entry is too large".into(),
                        ));
                    }
                    let mut text = String::new();
                    entry.read_to_string(&mut text).map_err(|e| mapper.map(e))?;
                    let expected = text.trim_end_matches('\n');
                    let actual = crate::fsutil::sha256_hex(manifest);
                    if expected != actual {
                        return Err(BackupError::HashMismatch {
                            entry: MANIFEST_ENTRY.into(),
                            expected: expected.chars().take(64).collect(),
                            actual,
                        });
                    }
                    digest_checked = true;
                }
                EntryKind::Database | EntryKind::RootFile { .. } => {
                    if seen.contains_key(&name) {
                        return Err(BackupError::Corrupt(format!("duplicate entry {name}")));
                    }
                    if size > limits.max_file_bytes {
                        return Err(BackupError::LimitExceeded(format!(
                            "{name} is {size} bytes"
                        )));
                    }
                    let target = route(&kind)?;
                    let mut out = match &target {
                        Some(path) => Some(create_new_file(path)?),
                        None => None,
                    };
                    let mut hasher = Sha256::new();
                    let mut copied = 0u64;
                    loop {
                        let n = match entry.read(&mut buf) {
                            Ok(0) => break,
                            Ok(n) => n,
                            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                            Err(e) => return Err(mapper.map(e)),
                        };
                        hasher.update(&buf[..n]);
                        if let (Some(file), Some(path)) = (&mut out, &target) {
                            file.write_all(&buf[..n])
                                .map_err(|e| BackupError::io_at("write", path, e))?;
                        }
                        copied += n as u64;
                        bytes_done += n as u64;
                    }
                    if copied != size {
                        return Err(BackupError::Truncated(format!(
                            "{name} has {copied} of {size} bytes"
                        )));
                    }
                    if let (Some(file), Some(path)) = (out, &target) {
                        file.sync_all()
                            .map_err(|e| BackupError::io_at("sync", path, e))?;
                    }
                    control.report(Progress {
                        phase,
                        bytes_done,
                        bytes_total: None,
                        files_done: seen.len() as u64 + 1,
                        files_total: None,
                        current: Some(name.clone()),
                    });
                    seen.insert(
                        name,
                        Seen {
                            size,
                            sha256: finish_hex(hasher),
                            written: target,
                        },
                    );
                }
            }
        }
    }

    let manifest_bytes =
        manifest_bytes.ok_or_else(|| BackupError::MissingEntry(MANIFEST_ENTRY.into()))?;
    if !digest_checked {
        return Err(BackupError::MissingEntry(
            crate::paths::MANIFEST_DIGEST_ENTRY.into(),
        ));
    }

    // Read every layer to its end: this is what verifies the gzip checksum
    // and (for encrypted archives) the final authenticated chunk, and it
    // rejects anything appended after the archive.
    let mut guarded = archive.into_inner();
    loop {
        let n = match guarded.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(mapper.map(e)),
        };
        if buf[..n].iter().any(|b| *b != 0) {
            return Err(BackupError::Corrupt(
                "data follows the end of the archive".into(),
            ));
        }
    }
    let mut rest = guarded.inner.inner.into_inner();
    let trailing = rest.fill_buf().map_err(|e| mapper.map(e))?;
    if !trailing.is_empty() {
        return Err(BackupError::Corrupt(
            "data follows the compressed stream".into(),
        ));
    }
    drop(rest);
    let (hasher, consumed) = {
        let mut state = state.borrow_mut();
        (std::mem::take(&mut state.0), state.1)
    };
    if consumed != archive_size {
        return Err(BackupError::Corrupt(format!(
            "read {consumed} of {archive_size} bytes of the archive file"
        )));
    }
    let archive_sha256 = finish_hex(hasher);

    // Now the manifest can be parsed and everything compared with it.
    let manifest: Manifest = serde_json::from_slice(&manifest_bytes)
        .map_err(|e| BackupError::BadManifest(e.to_string()))?;
    manifest.validate()?;
    if manifest.encrypted != encrypted {
        return Err(BackupError::BadManifest(format!(
            "the manifest says encrypted = {} but the file is {}",
            manifest.encrypted,
            if encrypted {
                "encrypted"
            } else {
                "not encrypted"
            }
        )));
    }

    let mut files_verified = 0u64;
    let mut bytes_verified = 0u64;
    for expected in std::iter::once(&manifest.database).chain(manifest.files.iter()) {
        let Some(found) = seen.remove(&expected.path) else {
            return Err(BackupError::MissingEntry(expected.path.clone()));
        };
        if found.size != expected.size || found.sha256 != expected.sha256 {
            return Err(BackupError::HashMismatch {
                entry: expected.path.clone(),
                expected: format!("{} ({} bytes)", expected.sha256, expected.size),
                actual: format!("{} ({} bytes)", found.sha256, found.size),
            });
        }
        files_verified += 1;
        bytes_verified += found.size;
    }
    for discarded in &manifest.discarded_entries {
        if let Some(found) = seen.remove(discarded)
            && let Some(path) = found.written
        {
            remove_file_if_exists(&path).map_err(|e| BackupError::io_at("remove", &path, e))?;
        }
    }
    if let Some(name) = seen.keys().min() {
        return Err(BackupError::UnexpectedEntry(name.clone()));
    }
    debug_assert!(manifest.database.path == DB_ENTRY);

    Ok(ReadOutcome {
        manifest,
        archive_sha256,
        archive_size,
        encrypted,
        files_verified,
        bytes_verified,
    })
}

struct Seen {
    size: u64,
    sha256: String,
    written: Option<PathBuf>,
}

fn create_new_file(path: &Path) -> BackupResult<File> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| BackupError::io_at("create directory", parent, e))?;
    }
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|e| BackupError::io_at("create", path, e))
}
