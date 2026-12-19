//! Undo of an employee's file changes.
//!
//! Before a run first writes a file, [`Undo::snapshot_before_write`] stores
//! the file's prior content (or that it did not exist) in a content-addressed
//! store under the app-data folder, once per path per run. After the write,
//! [`Undo::record_after_write`] (or [`Undo::finish_run`] at the end of the
//! run) records what the run left behind. From that:
//!
//! - [`Undo::changes`] lists the run's files with a unified diff (text) or
//!   sizes and hashes (binary or very large changes);
//! - [`Undo::restore_run`] / [`Undo::restore_file`] put the prior content
//!   back. A file the owner edited after the run (its hash is no longer the
//!   one the run wrote) is left alone and reported as a conflict unless
//!   `force` is set. Only a human [`aai_security::Actor`] may restore; every
//!   file yields an audit-ready [`RestoreRecord`], and what a restore
//!   overwrote is kept in the store;
//! - [`Undo::prune`] drops old snapshots by age and total size, never those
//!   of runs marked kept ([`Undo::set_kept`]);
//! - [`Undo::rewind_files`] puts the run's files back as they were after one
//!   of its steps, from the per-step versions [`Undo::snapshot_before_step_write`]
//!   notes (see the `rewind` module).
//!
//! Every path must be absolute, free of `..`, and resolve (links and
//! junctions included) strictly inside one of the configured roots; see
//! [`paths`]. File I/O is plain `std::fs` inside the async methods (files
//! are capped by `UndoConfig::max_file_bytes`).

mod changes;
mod db;
mod diff;
mod error;
pub mod paths;
mod restore;
mod retention;
mod rewind;
mod snapshot;
mod store;
mod types;

pub use diff::unified as unified_diff;
pub use error::{UndoError, UndoResult};
pub use paths::{ResolvedPath, Roots};
pub use rewind::{RewindAction, RewindFile, StepState};
pub use store::sha256_hex;
pub use types::*;

use aai_storage::Db;
use aai_storage::sqlx::SqlitePool;
use store::BlobStore;

/// The undo service. Cheap to clone.
#[derive(Clone)]
pub struct Undo {
    pool: SqlitePool,
    store: BlobStore,
    roots: Roots,
    max_file_bytes: u64,
}

impl Undo {
    /// Create the snapshot store folder if needed and canonicalise the roots
    /// (each must be an existing directory).
    pub fn new(db: &Db, config: UndoConfig) -> UndoResult<Self> {
        Ok(Self {
            pool: db.pool().clone(),
            store: BlobStore::open(&config.store_dir)?,
            roots: Roots::new(&config.roots)?,
            max_file_bytes: config.max_file_bytes,
        })
    }

    /// The allowed roots, canonicalised.
    pub fn roots(&self) -> &Roots {
        &self.roots
    }

    /// Check a path against the allowed roots without touching anything.
    pub fn resolve(&self, path: &std::path::Path) -> UndoResult<ResolvedPath> {
        self.roots.resolve(path)
    }
}

fn now() -> chrono::DateTime<chrono::Utc> {
    chrono::Utc::now()
}
