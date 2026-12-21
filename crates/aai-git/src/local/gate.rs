//! Keeps Git commands and an update of Git itself apart.
//!
//! An update replaces Git's own files, so while one holds the gate every
//! command is refused with the reason, and an update cannot take the gate
//! while a command runs.

use crate::error::{GitError, GitResult};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

#[derive(Debug, Default)]
struct State {
    commands: usize,
    held: bool,
}

/// Shared by every clone of one [`super::GitCli`].
#[derive(Debug, Clone, Default)]
pub struct GitGate(Arc<Mutex<State>>);

impl GitGate {
    /// Both fields are plain values, so a panic elsewhere leaves them usable.
    fn lock(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Refuse new commands until the hold is dropped. `None`: a command is
    /// running, or something else holds the gate.
    pub fn try_hold(&self) -> Option<GitHold> {
        let mut s = self.lock();
        if s.held || s.commands > 0 {
            return None;
        }
        s.held = true;
        Some(GitHold(self.clone()))
    }

    pub(super) fn enter(&self) -> GitResult<Running> {
        let mut s = self.lock();
        if s.held {
            return Err(GitError::Updating);
        }
        s.commands += 1;
        Ok(Running(self.clone()))
    }
}

/// Git is being updated until this is dropped.
#[derive(Debug)]
#[must_use = "dropping it lets Git commands run again"]
pub struct GitHold(GitGate);

impl Drop for GitHold {
    fn drop(&mut self) {
        self.0.lock().held = false;
    }
}

/// One command is running.
pub(super) struct Running(GitGate);

impl Drop for Running {
    fn drop(&mut self) {
        let mut s = self.0.lock();
        s.commands = s.commands.saturating_sub(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::local::GitCli;

    #[tokio::test]
    async fn an_update_and_commands_exclude_each_other() {
        // The program does not exist, so a command that is let through says so.
        let cli = GitCli::new().with_program("no-such-git-program");
        let gate = cli.gate().clone();

        let running = gate.enter().unwrap();
        assert!(gate.try_hold().is_none(), "a command runs");
        drop(running);

        let hold = gate.try_hold().unwrap();
        assert!(gate.try_hold().is_none(), "one update at a time");
        let refused = cli.clone().version().await.unwrap_err();
        assert!(matches!(refused, GitError::Updating), "{refused}");
        drop(hold);
        let ran = cli.version().await.unwrap_err();
        assert!(matches!(ran, GitError::GitUnavailable(_)), "{ran}");
        assert!(gate.try_hold().is_some(), "the failed command has ended");
    }
}
