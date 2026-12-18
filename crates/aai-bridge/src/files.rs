//! Secure file transfer: path confinement and the receiving state machine.
//!
//! A peer may only ever *offer* a file together with a relative path. The
//! receiver decides everything else:
//!
//! * the path is validated lexically ([`validate_relative_path`]) - no
//!   absolute paths, drive letters, UNC, `..`, alternate data streams, device
//!   names, or characters Windows interprets specially - and then resolved
//!   component by component below the granted root, refusing to walk through
//!   symlinks or junctions and re-checking containment on the canonical path;
//! * the size must not exceed the grant's cap, and no more bytes than
//!   announced are ever written;
//! * data goes to `<root>/.aai-partial/<sha256>-<size>.part` and is moved into
//!   place only after the SHA-256 of everything received matches the offer;
//! * an interrupted transfer leaves the partial file, and a new offer for the
//!   same content resumes after the bytes already present (they are re-hashed,
//!   so a corrupted partial is detected at the end and discarded).

use crate::error::{BridgeError, BridgeResult};
use crate::grants::FileGrant;
use data_encoding::HEXLOWER;
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use tokio::fs;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

/// Directory (directly below the granted root) holding incomplete transfers.
pub const PARTIAL_DIR: &str = ".aai-partial";
const MAX_PATH_CHARS: usize = 1024;
const MAX_COMPONENT_CHARS: usize = 255;
const MAX_DEPTH: usize = 32;
const HASH_BUFFER: usize = 64 * 1024;

fn reject(path: &str, why: &str) -> BridgeError {
    BridgeError::PathRejected(format!("{why}: {path:?}"))
}

fn is_reserved_device_name(component: &str) -> bool {
    // Windows resolves these in any directory, with any extension, in any case.
    let stem = component
        .split('.')
        .next()
        .unwrap_or(component)
        .trim_end_matches(' ')
        .to_ascii_uppercase();
    matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$" | "CLOCK$"
    ) || (stem.len() == 4
        && (stem.starts_with("COM") || stem.starts_with("LPT"))
        && stem.as_bytes()[3].is_ascii_digit())
}

/// Lexical validation of a peer-supplied relative path. Returns its
/// components. The same rules apply on every platform, so a path accepted on
/// one machine means the same thing on another.
pub fn validate_relative_path(path: &str) -> BridgeResult<Vec<String>> {
    if path.is_empty() {
        return Err(reject(path, "empty path"));
    }
    if path.chars().count() > MAX_PATH_CHARS {
        return Err(reject(
            &path.chars().take(64).collect::<String>(),
            "path too long",
        ));
    }
    if path.starts_with('/') || path.starts_with('\\') {
        return Err(reject(path, "absolute or UNC path"));
    }
    if path.contains(':') {
        return Err(reject(path, "drive letter or alternate data stream"));
    }
    let mut components = Vec::new();
    for component in path.split(['/', '\\']) {
        if component.is_empty() {
            return Err(reject(path, "empty path component"));
        }
        if component == "." || component == ".." {
            return Err(reject(path, "relative traversal"));
        }
        if component.chars().count() > MAX_COMPONENT_CHARS {
            return Err(reject(path, "path component too long"));
        }
        if component
            .chars()
            .any(|c| c.is_control() || matches!(c, '<' | '>' | '"' | '|' | '?' | '*'))
        {
            return Err(reject(path, "forbidden character"));
        }
        if component.ends_with('.') || component.ends_with(' ') || component.starts_with(' ') {
            return Err(reject(
                path,
                "component with leading space or trailing dot/space",
            ));
        }
        if is_reserved_device_name(component) {
            return Err(reject(path, "reserved device name"));
        }
        // 8.3 short names could alias another entry.
        if component.contains('~') {
            return Err(reject(path, "tilde in component"));
        }
        components.push(component.to_string());
    }
    if components.len() > MAX_DEPTH {
        return Err(reject(path, "path too deep"));
    }
    if components
        .first()
        .is_some_and(|c| c.eq_ignore_ascii_case(PARTIAL_DIR))
    {
        return Err(reject(path, "reserved directory"));
    }
    Ok(components)
}

async fn canonical_root(root: &Path) -> BridgeResult<PathBuf> {
    let canonical = fs::canonicalize(root).await.map_err(|e| {
        BridgeError::PathRejected(format!(
            "granted root {} is not usable: {e}",
            root.display()
        ))
    })?;
    if !fs::metadata(&canonical).await?.is_dir() {
        return Err(BridgeError::PathRejected(format!(
            "granted root {} is not a directory",
            root.display()
        )));
    }
    Ok(canonical)
}

/// Create (if needed) and verify one directory level below the root: it must
/// be a real directory, not a symlink or junction leading elsewhere.
async fn enter_directory(dir: &Path) -> BridgeResult<()> {
    match fs::symlink_metadata(dir).await {
        Ok(meta) if meta.file_type().is_symlink() => Err(BridgeError::PathRejected(format!(
            "{} is a link",
            dir.display()
        ))),
        Ok(meta) if meta.is_dir() => Ok(()),
        Ok(_) => Err(BridgeError::PathRejected(format!(
            "{} is not a directory",
            dir.display()
        ))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(fs::create_dir(dir).await?),
        Err(e) => Err(e.into()),
    }
}

/// Resolve a peer-supplied path to a location inside `root`, creating parent
/// directories. Fails if anything on the way leaves the root.
pub async fn resolve_in_root(root: &Path, relative: &str) -> BridgeResult<PathBuf> {
    let components = validate_relative_path(relative)?;
    let root = canonical_root(root).await?;
    let mut current = root.clone();
    let (file_name, dirs) = components
        .split_last()
        .ok_or_else(|| reject(relative, "empty path"))?;
    for dir in dirs {
        current.push(dir);
        enter_directory(&current).await?;
    }
    // Belt and braces: whatever the filesystem did, the parent must still be
    // inside the root once all links are resolved.
    let parent = fs::canonicalize(&current).await?;
    if !parent.starts_with(&root) {
        return Err(reject(relative, "resolves outside the granted root"));
    }
    let target = parent.join(file_name);
    match fs::symlink_metadata(&target).await {
        Ok(meta) if !meta.is_file() || meta.file_type().is_symlink() => {
            Err(reject(relative, "target exists and is not a regular file"))
        }
        Ok(_) => Ok(target),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(target),
        Err(e) => Err(e.into()),
    }
}

/// Size and lowercase hex SHA-256 of a file.
pub async fn hash_file(path: &Path) -> BridgeResult<(u64, String)> {
    let mut file = fs::File::open(path)
        .await
        .map_err(|e| BridgeError::Transfer(format!("open {}: {e}", path.display())))?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; HASH_BUFFER];
    let mut total = 0u64;
    loop {
        let n = file.read(&mut buffer).await?;
        if n == 0 {
            break;
        }
        hasher.update(&buffer[..n]);
        total += n as u64;
    }
    Ok((total, HEXLOWER.encode(&hasher.finalize())))
}

fn is_sha256_hex(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// Receiving side of one transfer.
pub(crate) struct IncomingFile {
    final_path: PathBuf,
    pub(crate) part_path: PathBuf,
    file: fs::File,
    hasher: Sha256,
    received: u64,
    size: u64,
    expected_sha256: String,
}

impl IncomingFile {
    /// Validate an offer against the grant and open the partial file. Returns
    /// the transfer state and the offset the sender should continue from.
    pub(crate) async fn begin(
        grant: &FileGrant,
        path: &str,
        size: u64,
        sha256: &str,
        overwrite: bool,
    ) -> BridgeResult<(Self, u64)> {
        if size > grant.max_file_bytes {
            return Err(BridgeError::Transfer(format!(
                "file of {size} bytes exceeds the granted maximum of {}",
                grant.max_file_bytes
            )));
        }
        if !is_sha256_hex(sha256) {
            return Err(BridgeError::Transfer(
                "sha256 must be 64 lowercase hex characters".into(),
            ));
        }
        let final_path = resolve_in_root(&grant.root, path).await?;
        if fs::try_exists(&final_path).await? && !(overwrite && grant.allow_overwrite) {
            return Err(BridgeError::Transfer(format!(
                "{path} already exists and may not be replaced"
            )));
        }
        let root = canonical_root(&grant.root).await?;
        let partial_dir = root.join(PARTIAL_DIR);
        enter_directory(&partial_dir).await?;
        let part_path = partial_dir.join(format!("{sha256}-{size}.part"));

        // Resume: keep what is there if it is a plausible prefix, re-hashing it.
        let mut hasher = Sha256::new();
        let mut received = 0u64;
        let existing = match fs::symlink_metadata(&part_path).await {
            Ok(meta) if meta.is_file() && !meta.file_type().is_symlink() && meta.len() <= size => {
                Some(meta.len())
            }
            Ok(_) => {
                fs::remove_file(&part_path).await?;
                None
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => return Err(e.into()),
        };
        let file = if let Some(len) = existing {
            let mut file = fs::OpenOptions::new()
                .read(true)
                .append(true)
                .open(&part_path)
                .await?;
            let mut buffer = vec![0u8; HASH_BUFFER];
            while received < len {
                let want = usize::try_from((len - received).min(HASH_BUFFER as u64))
                    .unwrap_or(HASH_BUFFER);
                let n = file.read(&mut buffer[..want]).await?;
                if n == 0 {
                    return Err(BridgeError::Transfer(
                        "partial file shrank while reading".into(),
                    ));
                }
                hasher.update(&buffer[..n]);
                received += n as u64;
            }
            file
        } else {
            fs::OpenOptions::new()
                .append(true)
                .create_new(true)
                .open(&part_path)
                .await?
        };
        Ok((
            Self {
                final_path,
                part_path,
                file,
                hasher,
                received,
                size,
                expected_sha256: sha256.to_string(),
            },
            received,
        ))
    }

    /// Append a chunk. Chunks must arrive in order and never exceed the
    /// announced size.
    pub(crate) async fn write(&mut self, offset: u64, data: &[u8]) -> BridgeResult<()> {
        if offset != self.received {
            return Err(BridgeError::Transfer(format!(
                "chunk at offset {offset}, expected {}",
                self.received
            )));
        }
        let end = self
            .received
            .checked_add(data.len() as u64)
            .ok_or_else(|| BridgeError::Transfer("offset overflow".into()))?;
        if end > self.size {
            return Err(BridgeError::Transfer(format!(
                "more data than the announced {} bytes",
                self.size
            )));
        }
        self.file.write_all(data).await?;
        // tokio writes in the background; flushing makes the chunk (and any
        // write error) definite before it is counted as received.
        self.file.flush().await?;
        self.hasher.update(data);
        self.received = end;
        Ok(())
    }

    /// Verify size and hash, then move the file into place.
    pub(crate) async fn finish(mut self) -> BridgeResult<PathBuf> {
        self.file.flush().await?;
        self.file.sync_all().await?;
        drop(self.file);
        if self.received != self.size {
            // Keep the partial: the sender may resume.
            return Err(BridgeError::Transfer(format!(
                "received {} of {} bytes",
                self.received, self.size
            )));
        }
        let actual = HEXLOWER.encode(&self.hasher.finalize());
        if actual != self.expected_sha256 {
            fs::remove_file(&self.part_path).await?;
            return Err(BridgeError::Transfer(
                "sha256 mismatch; partial data discarded".into(),
            ));
        }
        fs::rename(&self.part_path, &self.final_path).await?;
        Ok(self.final_path)
    }

    pub(crate) fn received(&self) -> u64 {
        self.received
    }
}

/// What the sender learns about a completed transfer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileReceipt {
    pub transfer_id: uuid::Uuid,
    pub size: u64,
    pub sha256: String,
    /// Bytes the receiver already had from an earlier, interrupted attempt.
    pub resumed_from: u64,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grant(root: &Path) -> FileGrant {
        FileGrant {
            root: root.to_path_buf(),
            max_file_bytes: 1024,
            allow_overwrite: false,
        }
    }

    fn sha(data: &[u8]) -> String {
        HEXLOWER.encode(&Sha256::digest(data))
    }

    #[test]
    fn escapes_are_rejected_lexically() {
        let bad = [
            "",
            "/etc/passwd",
            "\\Windows\\system32\\x",
            "\\\\server\\share\\x",
            "//server/share/x",
            "\\\\?\\C:\\x",
            "C:\\x",
            "C:x",
            "c:/x",
            "..",
            "../x",
            "a/../../x",
            "a\\..\\x",
            "a/./b",
            "a//b",
            "a/",
            "file.txt:stream",
            "file.txt::$DATA",
            "NUL",
            "nul.txt",
            "a/CON",
            "a/con.tar.gz",
            "COM1",
            "lpt9.log",
            "aux ",
            "a/b.",
            "a /b",
            "a/ b",
            "what?.txt",
            "a*b",
            "a<b",
            "a|b",
            "a\"b",
            "a\0b",
            "a\nb",
            "PROGRA~1/x",
            ".aai-partial/x.part",
            ".AAI-PARTIAL/x",
        ];
        for path in bad {
            assert!(
                validate_relative_path(path).is_err(),
                "{path:?} must be rejected"
            );
        }
        assert!(validate_relative_path(&"a/".repeat(40)).is_err());
        assert!(validate_relative_path(&"x".repeat(2000)).is_err());
        assert!(validate_relative_path(&format!("a/{}", "x".repeat(256))).is_err());

        for path in [
            "a.txt",
            "dir/sub/file.tar.gz",
            "dir\\file",
            ".hidden",
            "console.log",
            "com10",
            "a b/c d.txt",
            "...",
        ] {
            // "..." ends with a dot and must be rejected; everything else is fine.
            assert_eq!(
                validate_relative_path(path).is_ok(),
                path != "...",
                "{path:?}"
            );
        }
        assert_eq!(
            validate_relative_path("dir\\sub/f.txt").unwrap(),
            vec!["dir", "sub", "f.txt"]
        );
    }

    #[tokio::test]
    async fn resolution_stays_inside_the_root_and_refuses_links() {
        let outside = tempfile::tempdir().unwrap();
        let root = tempfile::tempdir().unwrap();
        let ok = resolve_in_root(root.path(), "a/b/c.txt").await.unwrap();
        assert!(ok.starts_with(fs::canonicalize(root.path()).await.unwrap()));
        assert!(root.path().join("a").join("b").is_dir());

        // A file where a directory is expected.
        fs::write(root.path().join("plain"), b"x").await.unwrap();
        assert!(resolve_in_root(root.path(), "plain/x.txt").await.is_err());
        // A directory where the file should go.
        assert!(resolve_in_root(root.path(), "a/b").await.is_err());
        // A missing or non-directory root.
        assert!(
            resolve_in_root(&root.path().join("missing"), "x")
                .await
                .is_err()
        );
        assert!(
            resolve_in_root(&root.path().join("plain"), "x")
                .await
                .is_err()
        );

        // A link inside the root pointing outside. Creating links may need
        // privileges on Windows; the check is exercised wherever it succeeds.
        let link = root.path().join("escape");
        #[cfg(windows)]
        let made = std::os::windows::fs::symlink_dir(outside.path(), &link).is_ok()
            || std::process::Command::new("cmd")
                .args(["/C", "mklink", "/J"])
                .arg(&link)
                .arg(outside.path())
                .output()
                .is_ok_and(|o| o.status.success());
        #[cfg(unix)]
        let made = std::os::unix::fs::symlink(outside.path(), &link).is_ok();
        if made {
            assert!(matches!(
                resolve_in_root(root.path(), "escape/x.txt").await,
                Err(BridgeError::PathRejected(_))
            ));
            assert!(!outside.path().join("x.txt").exists());
        } else {
            eprintln!("note: could not create a link on this machine; link escape not exercised");
        }
    }

    #[tokio::test]
    async fn a_transfer_is_verified_capped_and_moved_into_place() {
        let root = tempfile::tempdir().unwrap();
        let data = b"hello bridge";
        let g = grant(root.path());
        let (mut incoming, offset) =
            IncomingFile::begin(&g, "out/hello.txt", data.len() as u64, &sha(data), false)
                .await
                .unwrap();
        assert_eq!(offset, 0);
        incoming.write(0, &data[..5]).await.unwrap();
        // Out-of-order, overlapping and oversized chunks are refused.
        assert!(incoming.write(0, &data[..5]).await.is_err());
        assert!(incoming.write(7, &data[7..]).await.is_err());
        assert!(incoming.write(5, &[0u8; 100]).await.is_err());
        incoming.write(5, &data[5..]).await.unwrap();
        let path = incoming.finish().await.unwrap();
        assert_eq!(fs::read(&path).await.unwrap(), data);
        assert!(
            !root
                .path()
                .join(PARTIAL_DIR)
                .join(format!("{}-{}.part", sha(data), data.len()))
                .exists()
        );

        // Existing file: not replaced without both the request and the grant.
        assert!(
            IncomingFile::begin(&g, "out/hello.txt", 1, &sha(b"x"), false)
                .await
                .is_err()
        );
        assert!(
            IncomingFile::begin(&g, "out/hello.txt", 1, &sha(b"x"), true)
                .await
                .is_err()
        );
        let permissive = FileGrant {
            allow_overwrite: true,
            ..g.clone()
        };
        assert!(
            IncomingFile::begin(&permissive, "out/hello.txt", 1, &sha(b"x"), false)
                .await
                .is_err()
        );
        let (mut replace, _) =
            IncomingFile::begin(&permissive, "out/hello.txt", 1, &sha(b"x"), true)
                .await
                .unwrap();
        replace.write(0, b"x").await.unwrap();
        replace.finish().await.unwrap();
        assert_eq!(fs::read(&path).await.unwrap(), b"x");

        // Too large, bad hash syntax, escaping path.
        assert!(
            IncomingFile::begin(&g, "big.bin", 1025, &sha(b""), false)
                .await
                .is_err()
        );
        assert!(
            IncomingFile::begin(&g, "x.bin", 1, "ABC", false)
                .await
                .is_err()
        );
        assert!(matches!(
            IncomingFile::begin(&g, "../x.bin", 1, &sha(b"x"), false).await,
            Err(BridgeError::PathRejected(_))
        ));
    }

    #[tokio::test]
    async fn wrong_content_is_discarded_and_an_interrupted_transfer_resumes() {
        let root = tempfile::tempdir().unwrap();
        let g = grant(root.path());
        let data: Vec<u8> = (0..600u32).map(|i| (i % 251) as u8).collect();
        let digest = sha(&data);
        let part = root
            .path()
            .join(PARTIAL_DIR)
            .join(format!("{digest}-{}.part", data.len()));

        // Corrupted content: hash mismatch, nothing lands, partial removed.
        let (mut bad, _) = IncomingFile::begin(&g, "data.bin", data.len() as u64, &digest, false)
            .await
            .unwrap();
        let mut corrupted = data.clone();
        corrupted[10] ^= 0xFF;
        bad.write(0, &corrupted).await.unwrap();
        assert!(bad.finish().await.is_err());
        assert!(!root.path().join("data.bin").exists());
        assert!(!part.exists());

        // Interrupted after 250 bytes: the partial stays.
        let (mut first, _) = IncomingFile::begin(&g, "data.bin", data.len() as u64, &digest, false)
            .await
            .unwrap();
        first.write(0, &data[..250]).await.unwrap();
        assert_eq!(first.received(), 250);
        drop(first);
        assert!(part.exists());

        // Short delivery is an error but keeps the partial for a later resume.
        let (short, offset) =
            IncomingFile::begin(&g, "data.bin", data.len() as u64, &digest, false)
                .await
                .unwrap();
        assert_eq!(offset, 250);
        assert!(short.finish().await.is_err());
        assert!(part.exists());

        let (mut resumed, offset) =
            IncomingFile::begin(&g, "data.bin", data.len() as u64, &digest, false)
                .await
                .unwrap();
        assert_eq!(offset, 250);
        resumed.write(250, &data[250..]).await.unwrap();
        let path = resumed.finish().await.unwrap();
        assert_eq!(fs::read(path).await.unwrap(), data);
        assert_eq!(
            hash_file(&root.path().join("data.bin")).await.unwrap(),
            (600, digest)
        );
    }
}
