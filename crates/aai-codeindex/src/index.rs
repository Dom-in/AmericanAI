//! The incremental index of one worktree, stored as one JSON file in a
//! cache directory chosen by the caller (no database, no migration).
//!
//! A refresh walks the worktree (see [`crate::walk`]) and compares each
//! file's size and modification time with the stored entry. Only files whose
//! metadata changed are read; if their content hash is unchanged too, only
//! the metadata is updated, otherwise the symbols are extracted again.
//! Deleted files are dropped. The hash is FNV-1a 64: a change detector, not
//! a security measure.

use crate::lang::{Lang, language_name, looks_binary};
use crate::symbols::{Symbol, extract};
use crate::walk::walk;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use thiserror::Error;

/// Bumped whenever the stored layout or the extractors change meaning; an
/// index in another format is rebuilt.
pub const INDEX_FORMAT: u32 = 1;

#[derive(Debug, Error)]
pub enum IndexError {
    #[error("{path}: {source}")]
    Io {
        path: String,
        #[source]
        source: std::io::Error,
    },
    #[error("index file {path} could not be written: {source}")]
    Encode {
        path: String,
        #[source]
        source: serde_json::Error,
    },
}

fn io_err(path: &Path, source: std::io::Error) -> IndexError {
    IndexError::Io {
        path: path.display().to_string(),
        source,
    }
}

/// Bounds for indexing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IndexOptions {
    /// Larger files are skipped (counted in [`RefreshStats::skipped_large`]).
    pub max_file_bytes: u64,
    /// The walk stops after this many files ([`RefreshStats::truncated`]).
    pub max_files: usize,
}

impl Default for IndexOptions {
    fn default() -> Self {
        Self {
            max_file_bytes: 1024 * 1024,
            max_files: 100_000,
        }
    }
}

/// One indexed text file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileEntry {
    pub size: u64,
    pub mtime_ns: u64,
    pub hash: u64,
    /// Display language for counts (`rust`, `lua`, `json`, `other`, ...).
    pub language: String,
    /// Set when the language has a symbol extractor.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lang: Option<Lang>,
    pub lines: u32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub symbols: Vec<Symbol>,
}

/// What a refresh did.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct RefreshStats {
    pub files: usize,
    /// Read and (re-)extracted.
    pub reindexed: usize,
    /// Metadata changed but the content hash did not.
    pub touched: usize,
    pub unchanged: usize,
    pub removed: usize,
    pub skipped_binary: usize,
    pub skipped_sensitive: usize,
    pub skipped_large: usize,
    /// Paths that could not be read, with the reason.
    pub unreadable: Vec<String>,
    /// The walk hit `max_files`.
    pub truncated: bool,
    /// Why a stored index was discarded and rebuilt, if it was.
    pub rebuilt_because: Option<String>,
}

impl RefreshStats {
    pub fn changed(&self) -> bool {
        self.reindexed + self.touched + self.removed > 0 || self.rebuilt_because.is_some()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CodeIndex {
    format: u32,
    /// The worktree root the index describes (display form).
    root: String,
    files: BTreeMap<String, FileEntry>,
}

/// FNV-1a, 64 bit.
pub fn content_hash(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in bytes {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

impl CodeIndex {
    /// An empty index for `root`.
    pub fn new(root: &Path) -> Self {
        Self {
            format: INDEX_FORMAT,
            root: root.display().to_string(),
            files: BTreeMap::new(),
        }
    }

    /// The index file for `root` inside `cache_dir`. Several worktrees may
    /// share one cache directory; each gets its own file.
    pub fn cache_path(cache_dir: &Path, root: &Path) -> PathBuf {
        let key = root.display().to_string().replace('\\', "/");
        let key = if cfg!(windows) {
            key.to_lowercase()
        } else {
            key
        };
        cache_dir.join(format!(
            "codeindex-{:016x}.json",
            content_hash(key.as_bytes())
        ))
    }

    /// Load a stored index. `Ok(Err(reason))` means the file exists but is
    /// unusable (corrupt, other format, other root) and must be rebuilt.
    pub fn load(path: &Path, root: &Path) -> Result<Option<Result<Self, String>>, IndexError> {
        let bytes = match std::fs::read(path) {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(io_err(path, e)),
        };
        let index: Self = match serde_json::from_slice(&bytes) {
            Ok(i) => i,
            Err(e) => return Ok(Some(Err(format!("stored index is unreadable: {e}")))),
        };
        if index.format != INDEX_FORMAT {
            return Ok(Some(Err(format!(
                "stored index has format {}, this version writes {INDEX_FORMAT}",
                index.format
            ))));
        }
        if index.root != root.display().to_string() {
            return Ok(Some(Err("stored index describes another root".into())));
        }
        Ok(Some(Ok(index)))
    }

    /// Write atomically (temporary file, then rename).
    pub fn save(&self, path: &Path) -> Result<(), IndexError> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| io_err(dir, e))?;
        }
        let bytes = serde_json::to_vec(self).map_err(|source| IndexError::Encode {
            path: path.display().to_string(),
            source,
        })?;
        let tmp = path.with_extension(format!("json.tmp{}", std::process::id()));
        std::fs::write(&tmp, bytes).map_err(|e| io_err(&tmp, e))?;
        std::fs::rename(&tmp, path).map_err(|e| {
            let err = io_err(path, e);
            if let Err(cleanup) = std::fs::remove_file(&tmp) {
                tracing::warn!(path = %tmp.display(), error = %cleanup, "could not remove temporary index file");
            }
            err
        })
    }

    /// Load (or start) the index of `root` from `cache_dir`, bring it up to
    /// date and save it when anything changed.
    pub fn open(
        root: &Path,
        cache_dir: &Path,
        options: IndexOptions,
    ) -> Result<(Self, RefreshStats), IndexError> {
        let path = Self::cache_path(cache_dir, root);
        let (mut index, rebuilt_because) = match Self::load(&path, root)? {
            Some(Ok(index)) => (index, None),
            Some(Err(reason)) => {
                tracing::warn!(index = %path.display(), %reason, "rebuilding code index");
                (Self::new(root), Some(reason))
            }
            None => (Self::new(root), None),
        };
        let mut stats = index.refresh(root, options);
        stats.rebuilt_because = rebuilt_because;
        if stats.changed() || !path.exists() {
            index.save(&path)?;
        }
        Ok((index, stats))
    }

    /// Bring the index up to date with the files under `root`.
    pub fn refresh(&mut self, root: &Path, options: IndexOptions) -> RefreshStats {
        let walked = walk(root, options.max_file_bytes, options.max_files);
        let mut stats = RefreshStats {
            skipped_binary: walked.skipped_binary,
            skipped_sensitive: walked.skipped_sensitive,
            skipped_large: walked.skipped_large,
            unreadable: walked.unreadable,
            truncated: walked.truncated,
            ..RefreshStats::default()
        };
        let mut next: BTreeMap<String, FileEntry> = BTreeMap::new();
        for found in walked.files {
            let old = self.files.remove(&found.rel);
            if let Some(old) = &old
                && old.size == found.size
                && old.mtime_ns == found.mtime_ns
            {
                stats.unchanged += 1;
                next.insert(found.rel, old.clone());
                continue;
            }
            let bytes = match std::fs::read(&found.abs) {
                Ok(b) => b,
                Err(e) => {
                    stats.unreadable.push(format!("{}: {e}", found.rel));
                    stats.removed += usize::from(old.is_some());
                    continue;
                }
            };
            if looks_binary(&bytes) {
                stats.skipped_binary += 1;
                stats.removed += usize::from(old.is_some());
                continue;
            }
            let hash = content_hash(&bytes);
            if let Some(mut old) = old
                && old.hash == hash
            {
                stats.touched += 1;
                old.size = found.size;
                old.mtime_ns = found.mtime_ns;
                next.insert(found.rel, old);
                continue;
            }
            stats.reindexed += 1;
            let text = String::from_utf8_lossy(&bytes);
            let lang = Lang::of_path(&found.rel);
            let symbols = lang.map(|l| extract(l, &text)).unwrap_or_default();
            let entry = FileEntry {
                size: found.size,
                mtime_ns: found.mtime_ns,
                hash,
                language: language_name(&found.rel).to_string(),
                lang,
                lines: u32::try_from(text.lines().count()).unwrap_or(u32::MAX),
                symbols,
            };
            next.insert(found.rel, entry);
        }
        stats.removed += self.files.len();
        stats.files = next.len();
        self.files = next;
        stats
    }

    pub fn root(&self) -> &str {
        &self.root
    }

    /// Every indexed file by root-relative path, sorted.
    pub fn files(&self) -> &BTreeMap<String, FileEntry> {
        &self.files
    }

    pub fn file(&self, rel: &str) -> Option<&FileEntry> {
        self.files.get(rel)
    }

    /// Every symbol with its file, in path order.
    pub fn symbols(&self) -> impl Iterator<Item = (&str, &Symbol)> {
        self.files
            .iter()
            .flat_map(|(p, f)| f.symbols.iter().map(move |s| (p.as_str(), s)))
    }
}
