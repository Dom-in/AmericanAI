//! Things attached to a task beyond its own fields: links to related
//! artefacts and recorded dependency overrides.

use crate::actor::Actor;
use crate::ids::LinkId;
use aai_core::id::TaskId;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::str::FromStr;

/// What a [`TaskLink`] points at.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LinkKind {
    /// A path in a workspace or repository.
    File,
    /// A commit hash.
    Commit,
    /// A pull request (number or URL).
    PullRequest,
    Url,
    /// An agent run id.
    Run,
}

impl LinkKind {
    pub const ALL: [LinkKind; 5] = [
        LinkKind::File,
        LinkKind::Commit,
        LinkKind::PullRequest,
        LinkKind::Url,
        LinkKind::Run,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            LinkKind::File => "file",
            LinkKind::Commit => "commit",
            LinkKind::PullRequest => "pull_request",
            LinkKind::Url => "url",
            LinkKind::Run => "run",
        }
    }
}

impl FromStr for LinkKind {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        LinkKind::ALL
            .into_iter()
            .find(|v| v.as_str() == s)
            .ok_or_else(|| format!("unknown link kind {s:?}"))
    }
}

/// A related file, commit, pull request, URL or run. A task holds each
/// `(kind, reference)` pair at most once.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskLink {
    pub id: LinkId,
    pub task: TaskId,
    pub kind: LinkKind,
    /// The path, hash, PR number/URL, URL or run id.
    pub reference: String,
    /// Optional human label. May be empty.
    pub title: String,
    pub added_by: Actor,
    pub created_at: DateTime<Utc>,
}

/// Input for `TaskService::add_link`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewLink {
    pub kind: LinkKind,
    pub reference: String,
    #[serde(default)]
    pub title: String,
}

impl NewLink {
    pub fn new(kind: LinkKind, reference: impl Into<String>) -> Self {
        Self {
            kind,
            reference: reference.into(),
            title: String::new(),
        }
    }

    pub fn titled(mut self, title: impl Into<String>) -> Self {
        self.title = title.into();
        self
    }
}

/// An authorised decision that `task` may start although `depends_on` is not
/// complete. The dependency edge stays; only its gate on starting is lifted.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DependencyOverride {
    pub task: TaskId,
    pub depends_on: TaskId,
    /// Who decided.
    pub actor: Actor,
    pub justification: String,
    pub created_at: DateTime<Utc>,
}
