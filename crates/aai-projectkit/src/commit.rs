//! Checking an agent's commit message against the repository's convention
//! before the commit is made.

use crate::detect::conventional_parts;
use crate::profile::{CommitConvention, CommitStyle, ScopeRule};
use serde::{Deserialize, Serialize};

/// Longest subject line accepted, and the length above which a warning is given.
pub const MAX_SUBJECT: usize = 100;
pub const WARN_SUBJECT: usize = 72;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommitCheck {
    /// No problems: the message may be used.
    pub ok: bool,
    /// Must be fixed before committing.
    pub problems: Vec<String>,
    /// Worth fixing; does not block.
    pub warnings: Vec<String>,
}

pub fn validate_commit_message(message: &str, convention: &CommitConvention) -> CommitCheck {
    let mut c = CommitCheck::default();
    let mut lines = message.lines();
    let subject = lines.next().unwrap_or("").trim_end();
    if subject.trim().is_empty() {
        c.problems.push("the first line (subject) is empty".into());
    }
    let len = subject.chars().count();
    if len > MAX_SUBJECT {
        c.problems.push(format!(
            "the subject is {len} characters; keep it to {MAX_SUBJECT} at most"
        ));
    } else if len > WARN_SUBJECT {
        c.warnings.push(format!(
            "the subject is {len} characters; {WARN_SUBJECT} or fewer reads best"
        ));
    }
    if let Some(second) = lines.next() {
        if !second.trim().is_empty() {
            c.problems
                .push("leave a blank line between the subject and the body".into());
        }
    }
    if subject.ends_with('.') {
        c.warnings.push("the subject ends with a full stop".into());
    }
    if convention.style == CommitStyle::Conventional && !subject.trim().is_empty() {
        let shown = convention
            .template
            .as_ref()
            .map(|t| t.value.as_str())
            .unwrap_or("type(scope): what changed");
        match conventional_parts(subject) {
            None => c.problems.push(format!(
                "the subject must follow `{shown}`{}",
                convention
                    .example
                    .as_deref()
                    .map(|e| format!(", for example `{e}`"))
                    .unwrap_or_default()
            )),
            Some((ty, has_scope)) => {
                if !convention.types.is_empty() && !convention.types.contains(&ty) {
                    c.warnings.push(format!(
                        "type `{ty}` is not one this repository uses ({})",
                        convention.types.join(", ")
                    ));
                }
                if !has_scope && convention.scope == ScopeRule::Expected {
                    c.warnings
                        .push(format!("this repository usually names a scope: `{shown}`"));
                }
                let summary = subject.split_once(": ").map(|(_, s)| s).unwrap_or("");
                if summary.trim().is_empty() {
                    c.problems.push("say what changed after the colon".into());
                }
            }
        }
    }
    c.ok = c.problems.is_empty();
    c
}
