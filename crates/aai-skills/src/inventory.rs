//! File inventories and the canonical content hash.
//!
//! A package's identity for approval purposes is one SHA-256 computed over
//! the sorted list of `(path, size, file hash)` of every file in it. Anything
//! that changes a byte, renames a file, or adds or removes one changes the
//! hash, which is what makes "the user approved exactly this" checkable later.

use crate::error::{SkillError, SkillResult};
use crate::limits::Limits;
use crate::paths::{link_kind, normalize_relative};
use crate::signature::SIGNATURE_FILE;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs;
use std::io::Read;
use std::path::Path;

/// Domain separator so this hash can never collide with another use of SHA-256 in the product.
const CONTENT_HASH_DOMAIN: &[u8] = b"aai-package-content-v1\0";

/// One file in a package, relative to the package root, forward slashes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileEntry {
    pub path: String,
    pub size: u64,
    /// Lowercase hex SHA-256 of the file's bytes.
    pub sha256: String,
}

/// Role of a bundled file inside a skill directory, from the Agent Skills layout conventions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FileKind {
    /// `SKILL.md` itself.
    Instructions,
    /// Under `references/`: documentation loaded on demand.
    Reference,
    /// Under `scripts/`: executable code. This crate never runs it.
    Script,
    /// Under `assets/`: templates, images, data.
    Asset,
    Other,
}

impl FileKind {
    /// Classify a path relative to the skill root.
    pub fn of(relative: &str) -> Self {
        if relative.eq_ignore_ascii_case("SKILL.md") {
            return Self::Instructions;
        }
        match relative.split('/').next() {
            Some("references") if relative.contains('/') => Self::Reference,
            Some("scripts") if relative.contains('/') => Self::Script,
            Some("assets") if relative.contains('/') => Self::Asset,
            _ => Self::Other,
        }
    }
}

/// A bundled file as seen from its skill: path relative to the skill directory.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillFile {
    pub path: String,
    pub size: u64,
    pub sha256: String,
    pub kind: FileKind,
}

/// Lowercase hex encoding.
pub fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        // Writing to a String cannot fail.
        let _ = write!(out, "{b:02x}");
    }
    out
}

/// Decode hex of any case. `None` if the input is not valid hex.
pub fn unhex(s: &str) -> Option<Vec<u8>> {
    if !s.len().is_multiple_of(2) || !s.is_ascii() {
        return None;
    }
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).ok())
        .collect()
}

/// Lowercase hex SHA-256 of a byte slice.
pub fn sha256_hex(bytes: &[u8]) -> String {
    hex(Sha256::digest(bytes).as_slice())
}

fn hash_file(path: &Path, rel: &str) -> SkillResult<(u64, String)> {
    let mut file = fs::File::open(path).map_err(|e| SkillError::io(format!("opening {rel}"), e))?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
    let mut total = 0u64;
    loop {
        let n = file
            .read(&mut buf)
            .map_err(|e| SkillError::io(format!("reading {rel}"), e))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        total += n as u64;
    }
    Ok((total, hex(hasher.finalize().as_slice())))
}

/// List and hash every file under `root`, sorted by path.
///
/// Fails rather than skips when it meets something that should not be in an
/// installed package: a link or reparse point, a name that is not valid
/// Unicode or not a safe relative path, or more content than the limits allow.
/// Callers treat any failure on an *installed* package as tampering.
pub fn inventory(root: &Path, limits: &Limits) -> SkillResult<Vec<FileEntry>> {
    let mut out = Vec::new();
    let mut total = 0u64;
    let mut entries = 0usize;
    walk(root, "", limits, &mut out, &mut total, &mut entries)?;
    out.sort_by(|a, b| a.path.as_bytes().cmp(b.path.as_bytes()));
    Ok(out)
}

fn walk(
    dir: &Path,
    prefix: &str,
    limits: &Limits,
    out: &mut Vec<FileEntry>,
    total: &mut u64,
    entries: &mut usize,
) -> SkillResult<()> {
    let read = fs::read_dir(dir)
        .map_err(|e| SkillError::io(format!("listing {}", display_rel(prefix)), e))?;
    for entry in read {
        let entry =
            entry.map_err(|e| SkillError::io(format!("listing {}", display_rel(prefix)), e))?;
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            return Err(SkillError::Invalid(format!(
                "file name under {} is not valid Unicode",
                display_rel(prefix)
            )));
        };
        let rel = if prefix.is_empty() {
            name.to_string()
        } else {
            format!("{prefix}/{name}")
        };
        let normal = normalize_relative(&rel).map_err(|r| SkillError::path(rel.clone(), r))?;
        *entries += 1;
        if *entries > limits.max_files {
            return Err(SkillError::LimitExceeded(format!(
                "more than {} files",
                limits.max_files
            )));
        }
        let path = entry.path();
        let md = fs::symlink_metadata(&path)
            .map_err(|e| SkillError::io(format!("inspecting {rel}"), e))?;
        if let Some(reason) = link_kind(&md) {
            return Err(SkillError::path(rel, reason));
        }
        if md.is_dir() {
            walk(&path, &normal, limits, out, total, entries)?;
        } else if md.is_file() {
            if md.len() > limits.max_file_bytes {
                return Err(SkillError::TooLarge {
                    what: format!("file {rel}"),
                    limit: limits.max_file_bytes,
                });
            }
            let (size, sha256) = hash_file(&path, &rel)?;
            *total += size;
            if *total > limits.max_total_bytes {
                return Err(SkillError::LimitExceeded(format!(
                    "more than {} bytes in total",
                    limits.max_total_bytes
                )));
            }
            out.push(FileEntry {
                path: normal,
                size,
                sha256,
            });
        } else {
            return Err(SkillError::Invalid(format!(
                "{rel} is neither a file nor a directory"
            )));
        }
    }
    Ok(())
}

fn display_rel(prefix: &str) -> &str {
    if prefix.is_empty() {
        "the package root"
    } else {
        prefix
    }
}

/// The canonical content hash of a file set.
///
/// Input is sorted by path bytes regardless of the order given. The detached
/// signature file is excluded so that signing a package does not change the
/// hash being signed. Each field is length-prefixed, so no two different file
/// sets can produce the same byte stream.
pub fn content_hash(files: &[FileEntry]) -> String {
    let mut sorted: Vec<&FileEntry> = files.iter().filter(|f| f.path != SIGNATURE_FILE).collect();
    sorted.sort_by(|a, b| a.path.as_bytes().cmp(b.path.as_bytes()));
    let mut hasher = Sha256::new();
    hasher.update(CONTENT_HASH_DOMAIN);
    hasher.update((sorted.len() as u64).to_le_bytes());
    for f in sorted {
        hasher.update((f.path.len() as u64).to_le_bytes());
        hasher.update(f.path.as_bytes());
        hasher.update(f.size.to_le_bytes());
        hasher.update((f.sha256.len() as u64).to_le_bytes());
        hasher.update(f.sha256.as_bytes());
    }
    hex(hasher.finalize().as_slice())
}

/// The files belonging to one skill, re-based onto the skill directory.
pub fn skill_files(package_files: &[FileEntry], rel_dir: &str) -> Vec<SkillFile> {
    let prefix = format!("{rel_dir}/");
    package_files
        .iter()
        .filter_map(|f| {
            let rel = f.path.strip_prefix(&prefix)?;
            Some(SkillFile {
                path: rel.to_string(),
                size: f.size,
                sha256: f.sha256.clone(),
                kind: FileKind::of(rel),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(path: &str, body: &[u8]) -> FileEntry {
        FileEntry {
            path: path.into(),
            size: body.len() as u64,
            sha256: sha256_hex(body),
        }
    }

    #[test]
    fn sha256_matches_known_vector() {
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(unhex("BA78").unwrap(), vec![0xba, 0x78]);
        assert!(unhex("zz").is_none());
        assert!(unhex("abc").is_none());
    }

    #[test]
    fn content_hash_is_order_independent_and_sensitive() {
        let a = entry("a.md", b"one");
        let b = entry("b/c.md", b"two");
        let h = content_hash(&[a.clone(), b.clone()]);
        assert_eq!(h, content_hash(&[b.clone(), a.clone()]));
        assert_ne!(h, content_hash(&[a.clone(), entry("b/c.md", b"twO")]));
        assert_ne!(h, content_hash(&[a.clone(), entry("b/d.md", b"two")]));
        assert_ne!(h, content_hash(std::slice::from_ref(&a)));
        // The detached signature does not take part.
        assert_eq!(h, content_hash(&[a, b, entry(SIGNATURE_FILE, b"sig")]));
    }

    #[test]
    fn inventory_lists_sorted_and_classifies() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("s/references")).unwrap();
        fs::create_dir_all(dir.path().join("s/scripts")).unwrap();
        fs::write(dir.path().join("s/SKILL.md"), "x").unwrap();
        fs::write(dir.path().join("s/references/r.md"), "yy").unwrap();
        fs::write(dir.path().join("s/scripts/run.py"), "zzz").unwrap();
        let files = inventory(dir.path(), &Limits::default()).unwrap();
        let paths: Vec<_> = files.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(
            paths,
            ["s/SKILL.md", "s/references/r.md", "s/scripts/run.py"]
        );
        let sk = skill_files(&files, "s");
        assert_eq!(sk[0].kind, FileKind::Instructions);
        assert_eq!(sk[1].kind, FileKind::Reference);
        assert_eq!(sk[2].kind, FileKind::Script);
        assert_eq!(sk[2].size, 3);
    }

    #[test]
    fn inventory_enforces_limits() {
        let dir = tempfile::tempdir().unwrap();
        for i in 0..5 {
            fs::write(dir.path().join(format!("f{i}")), vec![b'x'; 100]).unwrap();
        }
        let few = Limits {
            max_files: 3,
            ..Limits::default()
        };
        assert!(matches!(
            inventory(dir.path(), &few),
            Err(SkillError::LimitExceeded(_))
        ));
        let small = Limits {
            max_total_bytes: 250,
            ..Limits::default()
        };
        assert!(matches!(
            inventory(dir.path(), &small),
            Err(SkillError::LimitExceeded(_))
        ));
        let tiny = Limits {
            max_file_bytes: 50,
            ..Limits::default()
        };
        assert!(matches!(
            inventory(dir.path(), &tiny),
            Err(SkillError::TooLarge { .. })
        ));
    }
}
