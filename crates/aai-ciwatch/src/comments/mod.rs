//! Fix tasks from pull request review comments.
//!
//! Part of the same tick, GitHub client, rate-limit handling, emergency stop
//! and pauses as the CI watch ([`crate::CiWatcher::tick`]); it only reads two
//! more lists per pull request. Off until the owner switches it on and lists
//! the GitHub logins whose comments count.
//!
//! - A login is looked up when it is listed, and authors are matched by the
//!   numeric account id. The check runs here, on what GitHub reports, before any
//!   text is used. A comment by anyone else is never stored, shown to a
//!   model or counted.
//! - Read: comments on lines, and the summary text of a review. Not read:
//!   the PR's general conversation, and whether a thread was resolved (the
//!   REST API does not say).
//! - Comments written close together become one task. While the last task is
//!   still to be done, new comments wait for it.
//! - After `max_fix_tasks` tasks the owner is told once instead. An approval
//!   by a listed reviewer starts the count again.

pub mod model;
pub mod parse;
mod poll;
pub mod text;

pub use model::{CommentOutcome, CommentSettings, PrCommentStatus, Reviewer, Reviewers};
pub use parse::{CommentKind, ReviewComment};
pub use text::{
    COMMENT_FENCE_SOURCE, CommentAlert, CommentTaskRequest, FORGEJO_COMMENT_FENCE_SOURCE,
};
