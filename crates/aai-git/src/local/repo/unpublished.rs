//! What a push of a branch would send that `origin` does not have yet.

use super::Repo;
use crate::error::GitResult;
use crate::local::cli::check_ref;

/// Most of it that is read. Beyond this the answer is incomplete.
const MAX_BYTES: usize = 32 * 1024 * 1024;

/// The commits a push would send.
pub(crate) struct Unpublished {
    /// Authors and messages.
    pub messages: String,
    /// The patch of every commit on its own, so that what one commit adds and
    /// a later one removes is in it: both are sent.
    pub patches: String,
    pub truncated: bool,
}

impl Repo {
    /// Read from the local ref store, no network. Files that git treats as
    /// binary are included as they are: an attribute in the repository must
    /// not hide a text.
    pub(crate) async fn unpublished(&self, branch: &str) -> GitResult<Unpublished> {
        check_ref(branch, "branch")?;
        let range = [branch, "--not", "--remotes=origin", "--"];
        let messages = self
            .cli
            .run(
                self.cmd(["log", "--no-color", "--format=%an%n%ae%n%cn%n%ce%n%B"])
                    .args(range)
                    .max_stdout(MAX_BYTES),
            )
            .await?;
        let patches = self
            .cli
            .run(
                self.cmd([
                    "log",
                    "--no-color",
                    "--format=",
                    "--cc",
                    "-p",
                    "-U0",
                    "--text",
                    "--no-ext-diff",
                    "--no-textconv",
                    "--src-prefix=a/",
                    "--dst-prefix=b/",
                ])
                .args(range)
                .max_stdout(MAX_BYTES),
            )
            .await?;
        Ok(Unpublished {
            messages: messages.text(),
            patches: patches.text(),
            truncated: messages.truncated || patches.truncated,
        })
    }
}
