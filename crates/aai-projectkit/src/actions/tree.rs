//! The state of a work folder, so a test result is only ever used as proof
//! for the files it was made with.

use super::hex;
use super::plain_git;
use crate::error::{KitResult, ProjectKitError};
use aai_git::local::{DiffOptions, DiffTarget};
use sha2::{Digest, Sha256};
use std::path::Path;

/// Larger changes are not compared; such a run cannot be proof.
const MAX_PATCH_BYTES: usize = 16 * 1024 * 1024;
const MAX_NEW_FILES: usize = 500;
const MAX_NEW_BYTES: u64 = 32 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreeState {
    pub head: String,
    /// Digest of the commit and the changes to tracked files. `None`: too large to compare.
    pub tracked: Option<String>,
    /// Digest of [`Self::tracked`] and the new files git does not ignore.
    pub all: Option<String>,
    pub uncommitted: bool,
}

/// Read the state of the checkout in `folder`.
pub async fn tree_state(folder: &Path) -> KitResult<TreeState> {
    // Replace refs off; skipped tracked files hashed like new ones, since
    // their edits do not show in the diff.
    let repo = plain_git().at(folder);
    let head = repo.head_commit().await?;
    let status = repo.status().await?;
    let diff = repo
        .diff(
            &DiffTarget::Against(head.clone()),
            &DiffOptions {
                max_patch_bytes: MAX_PATCH_BYTES,
                context_lines: 0,
                ..DiffOptions::default()
            },
        )
        .await?;
    let mut state = TreeState {
        uncommitted: !status.is_clean(),
        tracked: None,
        all: None,
        head,
    };
    if diff.patch_truncated {
        return Ok(state);
    }
    let mut h = Sha256::new();
    h.update(state.head.as_bytes());
    h.update([0]);
    h.update(diff.patch.as_bytes());
    state.tracked = Some(hex(&h.clone().finalize()));
    let mut new_files: Vec<String> = status.untracked().into_iter().map(str::to_string).collect();
    new_files.extend(repo.masked().await?);
    let path = folder.to_path_buf();
    let at = folder.to_path_buf();
    let io = move |message: String| ProjectKitError::Io {
        path: at.clone(),
        message,
    };
    state.all = tokio::task::spawn_blocking(move || with_new_files(h, &path, new_files))
        .await
        .map_err(|e| io(e.to_string()))?
        .map_err(|e| io(e.to_string()))?;
    Ok(state)
}

fn with_new_files(
    mut h: Sha256,
    folder: &Path,
    mut files: Vec<String>,
) -> std::io::Result<Option<String>> {
    if files.len() > MAX_NEW_FILES {
        return Ok(None);
    }
    files.sort();
    let mut left = MAX_NEW_BYTES;
    for f in files {
        let path = folder.join(&f);
        let meta = std::fs::symlink_metadata(&path)?;
        h.update([0]);
        h.update(f.as_bytes());
        h.update([0]);
        if !meta.is_file() {
            continue;
        }
        match left.checked_sub(meta.len()) {
            Some(l) => left = l,
            None => return Ok(None),
        }
        h.update(Sha256::digest(std::fs::read(&path)?));
    }
    Ok(Some(hex(&h.finalize())))
}
