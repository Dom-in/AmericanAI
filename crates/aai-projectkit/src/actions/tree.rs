//! The state of a work folder, so a test result is only ever used as proof
//! for the files it was made with. Built on the same comparison as the
//! confirmation list ([`folder_changes`]): raw bytes against the stored
//! commit, nothing git could be told to overlook.

use super::{ChangedFile, folder_changes, hex};
use crate::error::KitResult;
use sha2::{Digest, Sha256};
use std::path::Path;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreeState {
    /// The commit the folder was compared with.
    pub head: String,
    /// Digest of the commit and the changes to files it holds.
    pub tracked: Option<String>,
    /// Digest of the commit and every difference, new files and folders
    /// (build output, installed packages) included.
    pub all: Option<String>,
    /// A file of the commit differs in the folder.
    pub uncommitted: bool,
}

fn digest(head: &str, changes: &[&ChangedFile]) -> String {
    let mut h = Sha256::new();
    h.update(head.as_bytes());
    for c in changes {
        h.update([0]);
        h.update(c.path.as_bytes());
        h.update([0]);
        h.update(c.sha256.as_bytes());
    }
    hex(&h.finalize())
}

/// The state of `folder` against `commit` of the repository at `clone`.
pub async fn tree_state(clone: &Path, folder: &Path, commit: &str) -> KitResult<TreeState> {
    let mut changes = folder_changes(clone, folder, commit).await?;
    changes.sort_by(|a, b| a.path.cmp(&b.path));
    let tracked: Vec<&ChangedFile> = changes.iter().filter(|c| c.in_commit).collect();
    let all: Vec<&ChangedFile> = changes.iter().collect();
    Ok(TreeState {
        head: commit.to_string(),
        tracked: Some(digest(commit, &tracked)),
        all: Some(digest(commit, &all)),
        uncommitted: !tracked.is_empty(),
    })
}
