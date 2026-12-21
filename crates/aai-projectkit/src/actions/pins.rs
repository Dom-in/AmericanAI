//! The files a command names. Approving `./scripts/setup.ps1` approves that
//! file's content too: an employee (or an update from the remote) changing
//! it must not change what an already approved button does.

use super::hex;
use crate::error::{KitResult, ProjectKitError};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::path::Path;

/// Larger files are not read for a pin; a command naming one is refused.
const MAX_PIN_BYTES: u64 = 20 * 1024 * 1024;

/// Endings a command may leave out of a program's name.
const IMPLIED_ENDINGS: [&str; 6] = ["", ".ps1", ".cmd", ".bat", ".exe", ".com"];

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct PinnedFile {
    /// Relative to the repository, `/` separated.
    pub path: String,
    pub sha256: String,
}

/// Every piece of the command that could be a path.
fn candidates(command: &str) -> BTreeSet<String> {
    command
        .split(|c: char| {
            c.is_whitespace()
                || matches!(
                    c,
                    '"' | '\''
                        | '`'
                        | ';'
                        | '|'
                        | '&'
                        | '('
                        | ')'
                        | '{'
                        | '}'
                        | ','
                        | '='
                        | '<'
                        | '>'
                )
        })
        .map(|t| t.replace('\\', "/"))
        .filter(|t| !t.is_empty() && !t.starts_with('-'))
        .collect()
}

fn digest_file(path: &Path, shown: &str) -> KitResult<String> {
    let io = |e: std::io::Error| ProjectKitError::Io {
        path: path.to_path_buf(),
        message: e.to_string(),
    };
    if std::fs::metadata(path).map_err(io)?.len() > MAX_PIN_BYTES {
        return Err(ProjectKitError::Invalid(format!(
            "{shown} is too large to check for changes, so a command cannot name it"
        )));
    }
    Ok(hex(&Sha256::digest(std::fs::read(path).map_err(io)?)))
}

/// Hash the files inside `root` that `command` names, looked up from the
/// folder it runs in and from the repository's top folder.
pub fn pin_files(
    root: &Path,
    working_directory: Option<&str>,
    command: &str,
) -> KitResult<Vec<PinnedFile>> {
    let io = |e: std::io::Error| ProjectKitError::Io {
        path: root.to_path_buf(),
        message: e.to_string(),
    };
    let real_root = std::fs::canonicalize(root).map_err(io)?;
    let cwd = working_directory.map_or_else(|| real_root.clone(), |d| real_root.join(d));
    let mut out = BTreeSet::new();
    for token in candidates(command) {
        for base in [&cwd, &real_root] {
            // Also as Windows finds it: `.\setup` runs setup.ps1 or setup.cmd.
            for ending in IMPLIED_ENDINGS {
                let name = format!("{token}{ending}");
                // Not a path, or no such file: nothing to pin.
                let Ok(real) = std::fs::canonicalize(base.join(&name)) else {
                    continue;
                };
                let Ok(rel) = real.strip_prefix(&real_root) else {
                    continue;
                };
                if !real.is_file() {
                    continue;
                }
                let path = rel.to_string_lossy().replace('\\', "/");
                let sha256 = digest_file(&real, &path)?;
                out.insert(PinnedFile { path, sha256 });
            }
        }
    }
    Ok(out.into_iter().collect())
}

/// The approved files that are different, missing or new in `root`.
pub fn changed_pins(
    root: &Path,
    working_directory: Option<&str>,
    command: &str,
    approved: &[PinnedFile],
) -> KitResult<Vec<String>> {
    let now = pin_files(root, working_directory, command)?;
    let mut changed: BTreeSet<String> = BTreeSet::new();
    changed.extend(
        approved
            .iter()
            .filter(|p| !now.contains(p))
            .map(|p| p.path.clone()),
    );
    changed.extend(
        now.iter()
            .filter(|p| !approved.contains(p))
            .map(|p| p.path.clone()),
    );
    Ok(changed.into_iter().collect())
}
