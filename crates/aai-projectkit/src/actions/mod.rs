//! Repository actions: one setup script and named commands (run tests, start
//! the dev server) per repository, each approved word for word by the owner
//! and pinned by hash.
//!
//! This module holds the model, the hash, the pinned files and the storage.
//! It runs nothing: the application takes an approved action through the same
//! shell guard as `shell.run` (see `aai-app` `repo_actions`).
//!
//! The hash says what was approved; the seal (an HMAC of it with a key the
//! app keeps in the OS credential store) says the app stored it after a
//! person approved it. Writing the database alone cannot make a command run.
//!
//! What the hash does and does not promise: it fixes the command text and
//! the content of files in the repository that the command names. It cannot
//! fix what those files or tools start in turn (`npm test` runs whatever
//! `package.json` says, `cargo test` runs the project's tests). The screen
//! says so next to the approve button.

mod pins;
mod project_files;
mod store;
mod tree;

pub use pins::{PinnedFile, changed_pins, pin_files};
pub use project_files::{
    ChangedFile, CodeState, code_state, commit_of, folder_changes, is_project_file, objects_git,
};
pub use store::RepoActionStore;
pub use tree::{TreeState, tree_state};

use crate::error::{KitResult, ProjectKitError};
use crate::plan::{MAX_COMMAND_CHARS, safe_relative};
use crate::testruns::TestCounts;
use aai_core::id::TaskId;
use aai_git::RepositoryId;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use uuid::Uuid;

pub const MAX_ACTIONS: usize = 30;
pub const MAX_NAME_CHARS: usize = 80;
/// Time limit when the owner sets none.
pub const DEFAULT_TIMEOUT_SECS: u64 = 1800;
/// The longest time limit the owner can set.
pub const MAX_TIMEOUT_SECS: u64 = 7200;
/// A server is stopped after this long even if nobody stops it.
pub const SERVER_LIMIT_SECS: u64 = 12 * 3600;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActionKind {
    /// Prepares a fresh work folder (install dependencies). One per repository.
    Setup,
    Test,
    Build,
    /// Keeps running until stopped.
    Server,
    Other,
}

impl ActionKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Setup => "setup",
            Self::Test => "test",
            Self::Build => "build",
            Self::Server => "server",
            Self::Other => "other",
        }
    }

    pub(crate) fn parse(s: &str) -> Option<Self> {
        [
            Self::Setup,
            Self::Test,
            Self::Build,
            Self::Server,
            Self::Other,
        ]
        .into_iter()
        .find(|k| k.as_str() == s)
    }

    /// Whether a finished run says something about the work itself. Setting
    /// up a folder and starting a server do not.
    pub fn can_be_proof(self) -> bool {
        matches!(self, Self::Test | Self::Build | Self::Other)
    }
}

/// What the owner types.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActionDraft {
    pub kind: ActionKind,
    pub name: String,
    pub command: String,
    #[serde(default)]
    pub working_directory: Option<String>,
    /// Ignored for a server.
    #[serde(default)]
    pub timeout_secs: Option<u64>,
}

impl ActionDraft {
    /// Trimmed and checked; the form every later step works on.
    pub fn checked(self) -> KitResult<Self> {
        let bad = |m: &str| Err(ProjectKitError::Invalid(m.into()));
        let name = self.name.trim().to_string();
        if name.is_empty() || name.chars().count() > MAX_NAME_CHARS {
            return bad(&format!("give a name of 1 to {MAX_NAME_CHARS} characters"));
        }
        if name.chars().any(char::is_control) {
            return bad("the name contains a control character");
        }
        let command = self.command.trim().replace("\r\n", "\n");
        if command.is_empty() || command.len() > MAX_COMMAND_CHARS {
            return bad(&format!(
                "the command is empty or longer than {MAX_COMMAND_CHARS} characters"
            ));
        }
        if let Some(c) = command.chars().find(|c| hides_text(*c)) {
            return bad(&format!(
                "the command contains the invisible character U+{:04X}; what runs would not be what you see",
                c as u32
            ));
        }
        let working_directory = self
            .working_directory
            .map(|d| d.trim().replace('\\', "/"))
            .filter(|d| !d.is_empty() && d != ".");
        if let Some(d) = &working_directory
            && !safe_relative(d)
        {
            return bad("the folder must be inside the repository");
        }
        let timeout_secs = match self.kind {
            ActionKind::Server => None,
            _ => {
                let t = self.timeout_secs.unwrap_or(DEFAULT_TIMEOUT_SECS);
                if !(1..=MAX_TIMEOUT_SECS).contains(&t) {
                    return bad(&format!(
                        "the time limit must be between 1 and {MAX_TIMEOUT_SECS} seconds"
                    ));
                }
                Some(t)
            }
        };
        Ok(Self {
            kind: self.kind,
            name,
            command,
            working_directory,
            timeout_secs,
        })
    }

    /// The hash the owner approves: everything that decides what runs.
    pub fn digest(&self, repository: RepositoryId, pins: &[PinnedFile]) -> KitResult<String> {
        let canonical = serde_json::to_vec(&(
            "repo-action/1",
            repository.to_string(),
            self.kind.as_str(),
            &self.name,
            &self.command,
            &self.working_directory,
            self.timeout_secs,
            pins,
        ))?;
        Ok(hex(&Sha256::digest(&canonical)))
    }

    /// The `shell.run` arguments for this command.
    pub fn shell_args(&self) -> serde_json::Value {
        let mut args = serde_json::json!({
            "command": self.command,
            "timeout_secs": self.timeout_secs.unwrap_or(SERVER_LIMIT_SECS),
        });
        if let Some(d) = &self.working_directory {
            args["cwd"] = serde_json::json!(d);
        }
        args
    }
}

/// Characters that make a command look different from what it is: controls
/// other than line breaks and tabs, and invisible or direction-changing
/// Unicode.
fn hides_text(c: char) -> bool {
    (c.is_control() && !matches!(c, '\n' | '\t'))
        || matches!(c, '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{2069}' | '\u{FEFF}' | '\u{00AD}')
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// An approved action.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RepoAction {
    pub id: Uuid,
    pub repository_id: RepositoryId,
    #[serde(flatten)]
    pub draft: ActionDraft,
    pub pinned_files: Vec<PinnedFile>,
    pub sha256: String,
    /// [`seal`] of this action; never sent to the screen.
    #[serde(skip)]
    pub seal: String,
    pub approved_by: String,
    pub approved_at: DateTime<Utc>,
}

impl RepoAction {
    /// Refuse a row whose content is not what was approved.
    pub fn verify(&self) -> KitResult<()> {
        if self.draft.digest(self.repository_id, &self.pinned_files)? != self.sha256 {
            return Err(ProjectKitError::Conflict(format!(
                "\"{}\" is not the text you approved; look at it and approve it again",
                self.draft.name
            )));
        }
        Ok(())
    }

    /// [`Self::verify`], and that the app sealed it with `key`.
    pub fn verify_sealed(&self, key: &SealKey) -> KitResult<()> {
        self.verify()?;
        use hmac::Mac;
        let mac = seal_mac(key, self.id, self.repository_id, &self.sha256)?;
        let given = unhex(&self.seal).unwrap_or_default();
        // Constant-time comparison.
        if mac.verify_slice(&given).is_err() {
            return Err(ProjectKitError::Conflict(format!(
                "\"{}\" was not approved in this app on this computer; look at it and approve it again",
                self.draft.name
            )));
        }
        Ok(())
    }
}

type HmacSha256 = hmac::Hmac<Sha256>;

/// The app's key for sealing approved actions, and the generation of the
/// seals: every approval or removal starts a new generation and re-seals the
/// actions that are still valid, so a sealed row from before, put back into
/// the database, no longer verifies. Both live in the OS credential store.
#[derive(Clone)]
pub struct SealKey {
    pub key: Vec<u8>,
    pub generation: u64,
}

impl std::fmt::Debug for SealKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SealKey")
            .field("generation", &self.generation)
            .finish_non_exhaustive()
    }
}

fn seal_mac(
    key: &SealKey,
    id: Uuid,
    repository: RepositoryId,
    sha256: &str,
) -> KitResult<HmacSha256> {
    use hmac::{KeyInit, Mac};
    let generation = key.generation.to_le_bytes();
    let mut mac = HmacSha256::new_from_slice(&key.key)
        .map_err(|e| ProjectKitError::Invalid(format!("unusable seal key: {e}")))?;
    for part in [
        "repo-action-seal/2".as_bytes(),
        &generation,
        id.as_bytes(),
        repository.to_string().as_bytes(),
        sha256.as_bytes(),
    ] {
        mac.update(&(part.len() as u64).to_le_bytes());
        mac.update(part);
    }
    Ok(mac)
}

/// The seal of an approved action: HMAC-SHA256 with the app's key over its
/// id, repository and hash.
pub fn seal(key: &SealKey, id: Uuid, repository: RepositoryId, sha256: &str) -> KitResult<String> {
    use hmac::Mac;
    Ok(hex(&seal_mac(key, id, repository, sha256)?
        .finalize()
        .into_bytes()))
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    if !s.len().is_multiple_of(2) {
        return None;
    }
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok())
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunStatus {
    Running,
    /// Exit code 0.
    Passed,
    /// Any other exit code.
    Failed,
    TimedOut,
    /// By the owner or the emergency stop.
    Stopped,
    /// The program could not be started; `error` says why.
    NotStarted,
    /// The app closed while it ran.
    Interrupted,
}

impl RunStatus {
    const ALL: [Self; 7] = [
        Self::Running,
        Self::Passed,
        Self::Failed,
        Self::TimedOut,
        Self::Stopped,
        Self::NotStarted,
        Self::Interrupted,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Passed => "passed",
            Self::Failed => "failed",
            Self::TimedOut => "timed_out",
            Self::Stopped => "stopped",
            Self::NotStarted => "not_started",
            Self::Interrupted => "interrupted",
        }
    }

    pub(crate) fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.as_str() == s)
    }
}

/// One run of an action, with its own copy of what ran.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ActionRun {
    pub id: Uuid,
    /// `None` once the action was removed.
    pub action_id: Option<Uuid>,
    pub repository_id: RepositoryId,
    pub task_id: Option<TaskId>,
    pub kind: ActionKind,
    pub name: String,
    pub command: String,
    pub sha256: String,
    pub folder: String,
    pub status: RunStatus,
    pub exit_code: Option<i32>,
    pub output: String,
    /// The beginning of a long output was dropped.
    pub output_cut: bool,
    pub error: Option<String>,
    pub head_commit: Option<String>,
    #[serde(skip)]
    pub tree_digest: Option<String>,
    /// The folder held changes that were not committed.
    pub uncommitted: bool,
    pub started_by: String,
    pub started_at: DateTime<Utc>,
    pub finished_at: Option<DateTime<Utc>>,
    /// The acceptance criterion this run was used as proof for.
    pub proof_criterion: Option<u32>,
}

/// How a run ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunEnd {
    pub status: RunStatus,
    pub exit_code: Option<i32>,
    pub output: String,
    pub output_cut: bool,
    pub error: Option<String>,
    pub tree_digest: Option<String>,
    /// Of a test: the counts its output reports.
    pub counts: Option<TestCounts>,
    /// Of a test: its code stayed as it was recorded at the start.
    pub code_kept: bool,
}
