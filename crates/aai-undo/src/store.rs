//! Content-addressed snapshot store: `<dir>/<first two hex>/<sha256 hex>`.
//! Identical content is stored once, whichever runs captured it.

use crate::error::{UndoError, UndoResult};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

pub fn sha256_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let digest = Sha256::digest(bytes);
    let mut s = String::with_capacity(64);
    for b in digest.iter() {
        s.push(HEX[(b >> 4) as usize] as char);
        s.push(HEX[(b & 0x0f) as usize] as char);
    }
    s
}

fn valid_hash(h: &str) -> bool {
    h.len() == 64
        && h.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// What a path holds right now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum DiskState {
    Absent,
    Present { hash: String, bytes: Vec<u8> },
}

impl DiskState {
    pub(crate) fn hash(&self) -> Option<&str> {
        match self {
            DiskState::Absent => None,
            DiskState::Present { hash, .. } => Some(hash),
        }
    }
}

/// Read a file (refusing directories and files over `limit` bytes).
pub(crate) fn read_state(path: &Path, limit: u64) -> UndoResult<DiskState> {
    let meta = match std::fs::metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(DiskState::Absent),
        Err(e) => return Err(UndoError::io(format!("inspecting {}", path.display()), e)),
    };
    if meta.is_dir() {
        return Err(UndoError::refused(path, "is a directory, not a file"));
    }
    if meta.len() > limit {
        return Err(UndoError::TooLarge {
            path: path.to_path_buf(),
            size: meta.len(),
            limit,
        });
    }
    let bytes =
        std::fs::read(path).map_err(|e| UndoError::io(format!("reading {}", path.display()), e))?;
    Ok(DiskState::Present {
        hash: sha256_hex(&bytes),
        bytes,
    })
}

/// Write through a temporary sibling and rename, so an interrupted write
/// never leaves a half-written file in place of the original.
pub(crate) fn write_atomic(target: &Path, bytes: &[u8]) -> UndoResult<()> {
    let dir = target
        .parent()
        .ok_or_else(|| UndoError::refused(target, "has no parent directory"))?;
    std::fs::create_dir_all(dir)
        .map_err(|e| UndoError::io(format!("creating {}", dir.display()), e))?;
    let name = target
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let tmp = dir.join(format!(
        ".{name}.{}.aai-undo-tmp",
        uuid::Uuid::now_v7().simple()
    ));
    std::fs::write(&tmp, bytes)
        .map_err(|e| UndoError::io(format!("writing {}", tmp.display()), e))?;
    if let Err(e) = std::fs::rename(&tmp, target) {
        if let Err(cleanup) = std::fs::remove_file(&tmp) {
            tracing::warn!(path = %tmp.display(), error = %cleanup, "could not remove temporary file after a failed replace");
        }
        return Err(UndoError::io(format!("replacing {}", target.display()), e));
    }
    Ok(())
}

#[derive(Debug, Clone)]
pub(crate) struct BlobStore {
    dir: PathBuf,
}

impl BlobStore {
    pub(crate) fn open(dir: &Path) -> UndoResult<Self> {
        std::fs::create_dir_all(dir)
            .map_err(|e| UndoError::io(format!("creating snapshot store {}", dir.display()), e))?;
        Ok(Self {
            dir: dir.to_path_buf(),
        })
    }

    fn path_of(&self, hash: &str) -> UndoResult<PathBuf> {
        if !valid_hash(hash) {
            return Err(UndoError::Corrupt(format!("invalid content hash {hash:?}")));
        }
        Ok(self.dir.join(&hash[..2]).join(hash))
    }

    /// Store `bytes` under `hash` unless already present.
    pub(crate) fn put(&self, hash: &str, bytes: &[u8]) -> UndoResult<()> {
        let path = self.path_of(hash)?;
        match std::fs::metadata(&path) {
            Ok(m) if m.len() == bytes.len() as u64 => return Ok(()),
            Ok(_) => tracing::warn!(%hash, "snapshot blob has the wrong size; rewriting it"),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(UndoError::io(format!("inspecting {}", path.display()), e)),
        }
        write_atomic(&path, bytes)
    }

    /// Load and verify a blob.
    pub(crate) fn get(&self, hash: &str) -> UndoResult<Vec<u8>> {
        let path = self.path_of(hash)?;
        let bytes = match std::fs::read(&path) {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Err(UndoError::Corrupt(format!("snapshot {hash} is missing")));
            }
            Err(e) => return Err(UndoError::io(format!("reading {}", path.display()), e)),
        };
        if sha256_hex(&bytes) != hash {
            return Err(UndoError::Corrupt(format!(
                "snapshot {hash} does not match its content"
            )));
        }
        Ok(bytes)
    }

    /// Delete a blob; a blob that is already gone is fine.
    pub(crate) fn remove(&self, hash: &str) -> UndoResult<()> {
        let path = self.path_of(hash)?;
        match std::fs::remove_file(&path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(UndoError::io(format!("deleting {}", path.display()), e)),
        }
    }
}
