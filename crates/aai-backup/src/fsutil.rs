//! Small filesystem and hashing helpers shared by the archive and restore code.

use sha2::{Digest, Sha256};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use crate::control::Control;
use crate::error::{BackupError, BackupResult};

pub(crate) const IO_BUF: usize = 128 * 1024;

pub(crate) fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        out.push(DIGITS[usize::from(b >> 4)] as char);
        out.push(DIGITS[usize::from(b & 0x0f)] as char);
    }
    out
}

pub(crate) fn sha256_hex(data: &[u8]) -> String {
    hex(Sha256::digest(data).as_slice())
}

pub(crate) fn finish_hex(hasher: Sha256) -> String {
    hex(hasher.finalize().as_slice())
}

/// SHA-256 and length of a file, read in bounded blocks.
pub(crate) fn sha256_file(path: &Path, control: &Control) -> BackupResult<(String, u64)> {
    let mut file = File::open(path).map_err(|e| BackupError::io_at("open", path, e))?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; IO_BUF];
    let mut total = 0u64;
    loop {
        control.check()?;
        let n = file
            .read(&mut buf)
            .map_err(|e| BackupError::io_at("read", path, e))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        total += n as u64;
    }
    Ok((finish_hex(hasher), total))
}

/// Flush a directory's entry table to disk where the platform allows it.
/// Windows offers no directory fsync; NTFS journals the rename itself.
pub(crate) fn sync_dir(dir: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        File::open(dir)?.sync_all()
    }
    #[cfg(not(unix))]
    {
        let _ = dir;
        Ok(())
    }
}

/// Write `bytes` to `path` so that a crash leaves either the old content or
/// the new content, never a mixture: temp file, fsync, rename, fsync parent.
pub(crate) fn write_atomic(path: &Path, bytes: &[u8]) -> BackupResult<()> {
    let parent = path.parent().ok_or_else(|| {
        BackupError::Invalid(format!("{} has no parent directory", path.display()))
    })?;
    fs::create_dir_all(parent).map_err(|e| BackupError::io_at("create directory", parent, e))?;
    let tmp = sibling_with_suffix(path, &format!(".tmp-{}", uuid::Uuid::now_v7().simple()));
    let result = (|| -> io::Result<()> {
        let mut f = OpenOptions::new().write(true).create_new(true).open(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        drop(f);
        fs::rename(&tmp, path)?;
        sync_dir(parent)
    })();
    if let Err(e) = result {
        // Best effort: the temp name is unique and never mistaken for the real file.
        if let Err(cleanup) = fs::remove_file(&tmp)
            && cleanup.kind() != io::ErrorKind::NotFound
        {
            tracing::warn!(path = %tmp.display(), error = %cleanup, "could not remove temporary file");
        }
        return Err(BackupError::io_at("write", path, e));
    }
    Ok(())
}

/// `path` with `suffix` appended to its file name (`a/b.db` + `-wal` = `a/b.db-wal`).
pub(crate) fn sibling_with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path
        .file_name()
        .map(|n| n.to_os_string())
        .unwrap_or_default();
    name.push(suffix);
    path.with_file_name(name)
}

/// Remove a file, treating "already gone" as success.
pub(crate) fn remove_file_if_exists(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

/// Remove a directory tree, treating "already gone" as success.
pub(crate) fn remove_dir_all_if_exists(path: &Path) -> io::Result<()> {
    match fs::remove_dir_all(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

/// `true` if something (file, directory or link) exists at `path`.
pub(crate) fn exists(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok()
}

/// Deletes a file when dropped unless disarmed. Used for partial outputs so a
/// failed or cancelled operation (including a panic) leaves nothing behind.
pub(crate) struct RemoveOnDrop {
    path: PathBuf,
    armed: bool,
    is_dir: bool,
}

impl RemoveOnDrop {
    pub(crate) fn file(path: PathBuf) -> Self {
        Self {
            path,
            armed: true,
            is_dir: false,
        }
    }

    pub(crate) fn dir(path: PathBuf) -> Self {
        Self {
            path,
            armed: true,
            is_dir: true,
        }
    }

    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    pub(crate) fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for RemoveOnDrop {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        let result = if self.is_dir {
            remove_dir_all_if_exists(&self.path)
        } else {
            remove_file_if_exists(&self.path)
        };
        if let Err(e) = result {
            tracing::warn!(path = %self.path.display(), error = %e, "could not remove temporary output");
        }
    }
}

/// Number of regular files and their total size under `dir` (links are not
/// followed). Used to describe what a restore would replace.
pub(crate) fn dir_stats(dir: &Path) -> io::Result<(u64, u64)> {
    let mut files = 0u64;
    let mut bytes = 0u64;
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for entry in fs::read_dir(&d)? {
            let entry = entry?;
            let meta = fs::symlink_metadata(entry.path())?;
            if meta.file_type().is_symlink() {
                continue;
            }
            if meta.is_dir() {
                stack.push(entry.path());
            } else if meta.is_file() {
                files += 1;
                bytes += meta.len();
            }
        }
    }
    Ok((files, bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_and_sha256_match_known_vectors() {
        assert_eq!(hex(&[0x00, 0xff, 0x1a]), "00ff1a");
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn write_atomic_replaces_and_leaves_no_temp_files() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("m.json");
        write_atomic(&p, b"one").unwrap();
        write_atomic(&p, b"two").unwrap();
        assert_eq!(fs::read(&p).unwrap(), b"two");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn remove_on_drop_removes_unless_disarmed() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("a");
        let b = dir.path().join("b");
        fs::write(&a, b"x").unwrap();
        fs::write(&b, b"x").unwrap();
        drop(RemoveOnDrop::file(a.clone()));
        let mut keep = RemoveOnDrop::file(b.clone());
        keep.disarm();
        drop(keep);
        assert!(!a.exists());
        assert!(b.exists());
    }

    #[test]
    fn sibling_suffix_appends_to_the_file_name() {
        assert_eq!(
            sibling_with_suffix(Path::new("x/app.db"), "-wal"),
            Path::new("x/app.db-wal")
        );
    }
}
