//! The folder of one chat answer: an empty one to run in and, beside it, the
//! files the program is given. All of it is removed afterwards.

use crate::error::{ExtAgentError, ExtResult};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// Folders older than this were left by a crash and are removed.
const LEFT_OVER: Duration = Duration::from_secs(60 * 60);

pub(super) struct ChatFolder {
    root: PathBuf,
}

impl ChatFolder {
    pub fn create(
        parent: &Path,
        prompt: &str,
        instructions: &str,
        settings: &str,
    ) -> ExtResult<Self> {
        std::fs::create_dir_all(parent)
            .map_err(|e| ExtAgentError::io("creating the chat folder", e))?;
        // A link here could lead the program, or the clean-up, elsewhere.
        let meta = std::fs::symlink_metadata(parent)
            .map_err(|e| ExtAgentError::io("checking the chat folder", e))?;
        if !meta.is_dir() {
            return Err(ExtAgentError::refused(parent, "is not a plain folder"));
        }
        let parent = dunce::canonicalize(parent)
            .map_err(|e| ExtAgentError::io("resolving the chat folder", e))?;
        remove_left_over(&parent);
        let folder = Self {
            root: parent.join(uuid::Uuid::now_v7().to_string()),
        };
        // `create_dir` fails on anything that is already there.
        std::fs::create_dir(&folder.root)
            .and_then(|()| std::fs::create_dir(folder.empty()))
            .map_err(|e| ExtAgentError::io("creating the answer's folder", e))?;
        for (path, text) in [
            (folder.prompt(), prompt),
            (folder.instructions(), instructions),
            (folder.settings(), settings),
        ] {
            std::fs::write(path, text)
                .map_err(|e| ExtAgentError::io("writing the answer's files", e))?;
        }
        Ok(folder)
    }

    /// The working folder: empty.
    pub fn empty(&self) -> PathBuf {
        self.root.join("empty")
    }

    pub fn prompt(&self) -> PathBuf {
        self.root.join("conversation.txt")
    }

    pub fn instructions(&self) -> PathBuf {
        self.root.join("instructions.txt")
    }

    pub fn settings(&self) -> PathBuf {
        self.root.join("settings.json")
    }
}

impl Drop for ChatFolder {
    fn drop(&mut self) {
        remove(&self.root);
    }
}

fn remove(path: &Path) {
    if let Err(e) = std::fs::remove_dir_all(path)
        && e.kind() != std::io::ErrorKind::NotFound
    {
        tracing::warn!(path = %path.display(), error = %e, "chat answer folder not removed");
    }
}

/// Only folders this module made (named by a UUID) are ever removed.
fn remove_left_over(parent: &Path) {
    let entries = match std::fs::read_dir(parent) {
        Ok(entries) => entries,
        Err(e) => {
            tracing::warn!(error = %e, "left-over chat folders not checked");
            return;
        }
    };
    for entry in entries.flatten() {
        let ours = entry
            .file_name()
            .to_str()
            .is_some_and(|n| uuid::Uuid::parse_str(n).is_ok());
        let old = entry.metadata().and_then(|m| m.modified()).is_ok_and(|t| {
            SystemTime::now()
                .duration_since(t)
                .is_ok_and(|d| d > LEFT_OVER)
        });
        if ours && old {
            remove(&entry.path());
        }
    }
}
