//! What a push of a branch would send that `origin` does not have yet.

use super::Repo;
use crate::error::GitResult;
use crate::local::cli::check_ref;

/// Most of it that is read. Beyond this the answer is incomplete.
const MAX_BYTES: usize = 32 * 1024 * 1024;

/// A replaced object is shown in place of the real one, and the real one is
/// what a push sends.
const NO_REPLACE: (&str, &str) = ("GIT_NO_REPLACE_OBJECTS", "1");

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
    ///
    /// `published`: a commit that is known to be on the host; without one,
    /// what this clone last saw of `origin`.
    pub(crate) async fn unpublished(
        &self,
        revision: &str,
        published: Option<&str>,
    ) -> GitResult<Unpublished> {
        check_ref(revision, "revision")?;
        if let Some(commit) = published {
            check_ref(commit, "revision")?;
        }
        let range = [
            revision,
            "--not",
            published.unwrap_or("--remotes=origin"),
            "--",
        ];
        let messages = self
            .cli
            .run(
                self.cmd(["log", "--no-color", "--format=%an%n%ae%n%cn%n%ce%n%B"])
                    .args(range)
                    .env(NO_REPLACE.0, NO_REPLACE.1)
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
                .env(NO_REPLACE.0, NO_REPLACE.1)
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
