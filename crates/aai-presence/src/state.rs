//! The facts the app hands to the presence service.
//!
//! Deliberately small: there is no field for task titles or descriptions,
//! prompts, file paths, employee conversations or credentials, so none of
//! them can reach Discord. The two free-text fields (company and repository
//! name) are sanitised again by the builder and only used at
//! [`crate::DetailLevel::Detailed`].

use serde::{Deserialize, Serialize};

/// What the company is mainly busy with right now, from the category of the
/// task being worked (or the kind of work: a review, a CI fix).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Focus {
    Feature,
    Bug,
    Improvement,
    Research,
    TechDebt,
    Infrastructure,
    Documentation,
    Testing,
    Release,
    ReviewingPullRequest,
    FixingCi,
    Planning,
    Other,
}

impl Focus {
    pub const ALL: [Focus; 13] = [
        Focus::Feature,
        Focus::Bug,
        Focus::Improvement,
        Focus::Research,
        Focus::TechDebt,
        Focus::Infrastructure,
        Focus::Documentation,
        Focus::Testing,
        Focus::Release,
        Focus::ReviewingPullRequest,
        Focus::FixingCi,
        Focus::Planning,
        Focus::Other,
    ];

    /// Map a task category as it is serialised by `aai-tasks`
    /// (`TaskCategory`, snake_case) to a focus. Unknown names are `Other`.
    /// Kept as a string mapping so this crate does not depend on `aai-tasks`.
    pub fn from_task_category(name: &str) -> Focus {
        match name {
            "feature" => Focus::Feature,
            "bug" => Focus::Bug,
            "improvement" => Focus::Improvement,
            "research" => Focus::Research,
            "tech_debt" => Focus::TechDebt,
            "infrastructure" => Focus::Infrastructure,
            "documentation" => Focus::Documentation,
            "testing" => Focus::Testing,
            "release" => Focus::Release,
            _ => Focus::Other,
        }
    }

    /// The fixed phrase shown for this focus.
    pub fn phrase(self) -> &'static str {
        match self {
            Focus::Feature => "Building a feature",
            Focus::Bug => "Fixing a bug",
            Focus::Improvement => "Improving the code",
            Focus::Research => "Researching",
            Focus::TechDebt => "Paying down tech debt",
            Focus::Infrastructure => "Working on infrastructure",
            Focus::Documentation => "Writing documentation",
            Focus::Testing => "Writing tests",
            Focus::Release => "Preparing a release",
            Focus::ReviewingPullRequest => "Reviewing a pull request",
            Focus::FixingCi => "Fixing CI",
            Focus::Planning => "Planning the work",
            Focus::Other => "Working on a task",
        }
    }
}

/// A snapshot of what AmericanAI is doing, for the presence.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct PresenceState {
    /// The app lock is engaged: the presence shows nothing about the work.
    pub locked: bool,
    /// The emergency stop is engaged: the presence says work is paused.
    pub stopped: bool,
    /// The company in focus (the one with the most work running), if any.
    pub company: Option<String>,
    /// Employees with a run in progress, across companies.
    pub working_employees: u32,
    /// What the busiest work is about.
    pub focus: Option<Focus>,
    /// The repository that work is in: a name such as `AmericasM` or
    /// `owner/AmericasM`. Anything that is not a plain repository name is
    /// dropped by the builder.
    pub repository: Option<String>,
    /// When this AmericanAI session started, Unix seconds.
    pub session_started: Option<i64>,
}

/// Longest company name shown.
const MAX_COMPANY_CHARS: usize = 48;
/// Longest repository name shown (GitHub's limit is 100).
const MAX_REPOSITORY_CHARS: usize = 64;

/// A company name fit to show, or `None`.
///
/// Control characters are removed and whitespace collapsed. Anything that
/// looks like a path or an address (contains `/`, `\`, `://` or `@`) is
/// dropped, since a name like that is not what the owner meant to share.
pub fn sanitize_company_name(name: &str) -> Option<String> {
    let cleaned: String = name
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if cleaned.is_empty() || cleaned.contains(['/', '\\', '@']) || cleaned.contains("://") {
        return None;
    }
    Some(crate::truncate_chars(&cleaned, MAX_COMPANY_CHARS))
}

/// A repository name fit to show, or `None`.
///
/// Accepts `name`, `owner/name`, a clone URL (`https://host/owner/name.git`,
/// `git@host:owner/name.git`) and keeps only the final `name`. The result must
/// use only the characters a GitHub repository name may (`A-Z a-z 0-9 . _ -`);
/// anything else, including any Windows path and anything starting with `/`,
/// `~` or `.`, is dropped.
pub fn sanitize_repository_name(name: &str) -> Option<String> {
    let trimmed = name.trim();
    if trimmed.is_empty()
        || trimmed.contains('\\')
        || trimmed.chars().any(char::is_whitespace)
        || trimmed.starts_with(['/', '~', '.'])
    {
        return None;
    }
    // A drive-letter path such as `C:/x/y` is a path, not a repository.
    let bytes = trimmed.as_bytes();
    if bytes.len() >= 2 && bytes[1] == b':' && bytes[0].is_ascii_alphabetic() {
        return None;
    }
    let last = trimmed.trim_end_matches('/').rsplit(['/', ':']).next()?;
    let last = last.strip_suffix(".git").unwrap_or(last);
    let valid = !last.is_empty()
        && last != "."
        && last != ".."
        && last
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'));
    valid.then(|| crate::truncate_chars(last, MAX_REPOSITORY_CHARS))
}
