//! What one look at a watched thing gave, and what is different from the
//! look before. Pure: no files, no network, no database.

use super::feed::{Entry, cut};
use aai_browser::sha256_hex;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashSet};

/// Most text about one change handed to the employee, in characters.
const MAX_CHANGE_CHARS: usize = 8_000;
/// Most entries, files or commits listed one by one.
const MAX_LISTED: usize = 30;
/// Longest line kept in a list of changed lines, in characters.
const MAX_LINE: usize = 400;
/// Feed entries remembered as already seen.
const MAX_SEEN: usize = 500;

/// What was there. Texts have had anything that looks like a password or key
/// removed before they get here.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Look {
    /// A page or a text file. `cut`: longer than a check reads.
    Text {
        text: String,
        cut: bool,
    },
    Feed(Vec<Entry>),
    /// Path to size and time of a folder's contents.
    Folder(BTreeMap<String, String>),
    /// A file that is not text, or too long to compare by its text.
    File {
        size: u64,
        modified: String,
    },
    /// The newest commits of a branch, newest first.
    Commits(Vec<Commit>),
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct Commit {
    pub sha: String,
    pub title: String,
    pub author: String,
}

/// The check's own state between looks (`automation_check_state.cursor`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct Seen {
    /// Digest of the source this belongs to: a look at one page is never
    /// compared with a look at another.
    pub source: String,
    pub kind: String,
    /// Digest of what was there; also the key of its stored text.
    pub hash: String,
}

/// The result of comparing two looks.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Compared {
    /// What the next look compares with, and its text to store.
    pub seen: Seen,
    pub stored: String,
    /// In words for the employee; `None`: nothing changed.
    pub change: Option<String>,
}

impl Look {
    fn kind(&self) -> &'static str {
        match self {
            Self::Text { .. } => "text",
            Self::Feed(_) => "feed",
            Self::Folder(_) => "folder",
            Self::File { .. } => "file",
            Self::Commits(_) => "commits",
        }
    }

    /// What is kept to compare the next look with.
    fn stored(&self, before: Option<&str>) -> String {
        match self {
            Self::Text { text, .. } => tidy(text),
            Self::Feed(entries) => {
                // Entries that dropped off the end of the feed stay known, so
                // one that comes back is not taken for a new one.
                let mut ids: Vec<&str> = entries.iter().map(|e| e.id.as_str()).collect();
                let old = seen_ids(before);
                let now: HashSet<&str> = ids.iter().copied().collect();
                ids.extend(old.iter().map(String::as_str).filter(|i| !now.contains(i)));
                ids.truncate(MAX_SEEN.max(entries.len()));
                json!(ids).to_string()
            }
            Self::Folder(files) => json!(files).to_string(),
            Self::File { size, modified } => format!("{size} {modified}"),
            Self::Commits(commits) => commits.first().map_or(String::new(), |c| c.sha.clone()),
        }
    }

    /// Compare with the look before: its state, and its stored text (`None`
    /// when that is missing, which is said rather than taken for no change).
    pub fn compare(&self, source: &str, before: Option<(&Seen, Option<&str>)>) -> Compared {
        let kind = self.kind();
        let old_text = before
            .filter(|(seen, _)| seen.kind == kind)
            .and_then(|(_, text)| text);
        let stored = self.stored(old_text);
        let seen = Seen {
            source: source.into(),
            kind: kind.into(),
            hash: sha256_hex(stored.as_bytes()),
        };
        let change = before
            .filter(|(old, _)| old.kind != seen.kind || old.hash != seen.hash)
            .and_then(|(old, _)| {
                if old.kind != kind {
                    return Some(match self {
                        // Practically the same thing, read another way.
                        Self::File { .. } => "The file changed and can no longer be compared line by line.".into(),
                        _ => format!("What is there is of another kind than before: it was \"{}\" and is now \"{kind}\".", old.kind),
                    });
                }
                match old_text {
                    Some(old) => self.change(old),
                    None => Some("Something changed. What it looked like before was not kept, so the difference cannot be shown.".into()),
                }
            });
        Compared {
            seen,
            stored,
            change: change.map(|c| cut(&c, MAX_CHANGE_CHARS)),
        }
    }

    /// The difference to the stored text of a look of the same kind.
    fn change(&self, old: &str) -> Option<String> {
        match self {
            Self::Text { text, cut } => Some(text_change(old, &tidy(text), *cut)),
            Self::Feed(entries) => {
                let known: HashSet<String> = seen_ids(Some(old)).into_iter().collect();
                let new: Vec<String> = entries
                    .iter()
                    .filter(|e| !known.contains(&e.id))
                    .map(entry_text)
                    .collect();
                list("New entries:", &new)
            }
            Self::Folder(files) => folder_change(old, files),
            Self::File { size, .. } => Some(format!(
                "The file was changed. It is now {size} bytes. It is not a text file, or it is too long to compare line by line."
            )),
            Self::Commits(commits) => {
                let new: Vec<&Commit> = commits.iter().take_while(|c| c.sha != old).collect();
                let lines: Vec<String> = new
                    .iter()
                    .map(|c| format!("{} {} ({})", cut(&c.sha, 11), c.title, c.author))
                    .collect();
                let mut text = list("New commits, newest first:", &lines)?;
                if new.len() == commits.len() {
                    text.push_str("\nThere may be more: the commit seen last time is not among the newest ones.");
                }
                Some(text)
            }
        }
    }
}

fn seen_ids(stored: Option<&str>) -> Vec<String> {
    stored
        .and_then(|s| serde_json::from_str(s).ok())
        .unwrap_or_default()
}

/// Lines without the spacing that differs from one download to the next.
fn tidy(text: &str) -> String {
    text.lines()
        .map(|l| l.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

fn entry_text(e: &Entry) -> String {
    let title = if e.title.is_empty() {
        "(no title)"
    } else {
        &e.title
    };
    let mut out = title.to_string();
    if let Some(link) = &e.link {
        out.push_str(&format!("\n  {link}"));
    }
    if !e.summary.is_empty() {
        out.push_str(&format!("\n  {}", e.summary));
    }
    out
}

/// A headed list, cut to what one task can use. `None` when it is empty.
fn list(heading: &str, items: &[String]) -> Option<String> {
    if items.is_empty() {
        return None;
    }
    let mut out = heading.to_string();
    for item in items.iter().take(MAX_LISTED) {
        out.push_str(&format!("\n- {item}"));
    }
    if items.len() > MAX_LISTED {
        out.push_str(&format!("\n…and {} more.", items.len() - MAX_LISTED));
    }
    Some(out)
}

/// Lines of `new` that are not in `old`, each as often as it was added.
fn lines_only_in(new: &str, old: &str) -> Vec<String> {
    let mut left: BTreeMap<&str, usize> = BTreeMap::new();
    for line in old.lines() {
        *left.entry(line).or_default() += 1;
    }
    new.lines()
        .filter(|line| match left.get_mut(line) {
            Some(n) if *n > 0 => {
                *n -= 1;
                false
            }
            _ => true,
        })
        .map(|line| cut(line, MAX_LINE))
        .collect()
}

fn text_change(old: &str, new: &str, was_cut: bool) -> String {
    let mut parts: Vec<String> = [
        list("Lines that are new:", &lines_only_in(new, old)),
        list("Lines that are gone:", &lines_only_in(old, new)),
    ]
    .into_iter()
    .flatten()
    .collect();
    if parts.is_empty() {
        parts.push("The same lines are there in another order.".into());
    }
    if was_cut {
        parts.push(
            "Only the first part of the text is compared: it is longer than a check reads.".into(),
        );
    }
    parts.join("\n\n")
}

fn folder_change(old: &str, files: &BTreeMap<String, String>) -> Option<String> {
    let old: BTreeMap<String, String> = serde_json::from_str(old).unwrap_or_default();
    let mut lines = Vec::new();
    for (path, state) in files {
        match old.get(path) {
            None => lines.push(format!("New: {path}")),
            Some(before) if before != state => lines.push(format!("Changed: {path}")),
            Some(_) => {}
        }
    }
    lines.extend(
        old.keys()
            .filter(|p| !files.contains_key(*p))
            .map(|p| format!("Gone: {p}")),
    );
    list("In the folder:", &lines)
}

/// The item a found change is reported as; `aai_workforce` hands its text to
/// the employee.
pub(super) fn item(what: &str, change: &str) -> Value {
    json!({ "what": what, "changed": change })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(t: &str) -> Look {
        Look::Text {
            text: t.into(),
            cut: false,
        }
    }

    /// Compare `new` with `old`, both from the same source.
    fn after(old: &Look, new: &Look) -> Option<String> {
        let first = old.compare("s", None);
        assert_eq!(first.change, None, "the first look is never a change");
        new.compare("s", Some((&first.seen, Some(&first.stored))))
            .change
    }

    fn entry(id: &str) -> Entry {
        Entry {
            id: id.into(),
            title: format!("Entry {id}"),
            link: None,
            summary: String::new(),
        }
    }

    #[test]
    fn spacing_is_not_a_change_and_changed_lines_are_named() {
        let old = text("Price: 10\n\n  Open  daily\nBye");
        assert_eq!(
            after(&old, &text("Price: 10\r\nOpen daily\n\n\nBye\n")),
            None
        );
        let change = after(&old, &text("Price: 12\nOpen daily\nBye")).unwrap();
        assert!(change.contains("new:\n- Price: 12"), "{change}");
        assert!(change.contains("gone:\n- Price: 10"), "{change}");
        assert!(!change.contains("Open daily"), "{change}");
        let moved = after(&old, &text("Bye\nPrice: 10\nOpen daily")).unwrap();
        assert!(moved.contains("another order"), "{moved}");
    }

    #[test]
    fn only_entries_never_seen_are_new() {
        let old = Look::Feed(vec![entry("2"), entry("1")]);
        assert_eq!(after(&old, &Look::Feed(vec![entry("2")])), None);
        let change = after(&old, &Look::Feed(vec![entry("3"), entry("2")])).unwrap();
        assert!(
            change.contains("Entry 3") && !change.contains("Entry 2"),
            "{change}"
        );
        // 1 dropped out and came back: still known.
        let a = old.compare("s", None);
        let b = Look::Feed(vec![entry("2")]).compare("s", Some((&a.seen, Some(&a.stored))));
        let c =
            Look::Feed(vec![entry("2"), entry("1")]).compare("s", Some((&b.seen, Some(&b.stored))));
        assert_eq!(c.change, None);
    }

    #[test]
    fn a_folder_names_what_came_changed_and_went() {
        let files = |f: &[(&str, &str)]| {
            Look::Folder(
                f.iter()
                    .map(|(p, s)| (p.to_string(), s.to_string()))
                    .collect(),
            )
        };
        let old = files(&[("a", "1"), ("b", "1"), ("c", "1")]);
        assert_eq!(after(&old, &old), None);
        let change = after(&old, &files(&[("a", "1"), ("b", "2"), ("d", "1")])).unwrap();
        assert_eq!(change, "In the folder:\n- Changed: b\n- New: d\n- Gone: c");
    }

    #[test]
    fn new_commits_are_listed_up_to_the_known_one() {
        let commits = |shas: &[&str]| {
            Look::Commits(
                shas.iter()
                    .map(|s| Commit {
                        sha: s.to_string(),
                        title: format!("Work {s}"),
                        author: "ann".into(),
                    })
                    .collect(),
            )
        };
        let old = commits(&["b", "a"]);
        assert_eq!(after(&old, &commits(&["b", "a"])), None);
        let change = after(&old, &commits(&["d", "c", "b"])).unwrap();
        assert!(change.contains("Work d") && change.contains("Work c"));
        assert!(!change.contains("Work b") && !change.contains("There may be more"));
        assert!(
            after(&old, &commits(&["z", "y"]))
                .unwrap()
                .contains("There may be more")
        );
    }

    #[test]
    fn a_missing_text_or_another_kind_is_a_change_never_silence() {
        let first = text("one").compare("s", None);
        let lost = text("two").compare("s", Some((&first.seen, None)));
        assert!(lost.change.unwrap().contains("cannot be shown"));
        let same = text("one").compare("s", Some((&first.seen, None)));
        assert_eq!(same.change, None);
        let other = Look::Feed(vec![entry("1")]).compare("s", Some((&first.seen, Some("one"))));
        assert!(other.change.unwrap().contains("another kind"));
    }

    #[test]
    fn a_huge_change_is_cut() {
        let long: String = (0..5000)
            .map(|i| format!("line {i} {}\n", "x".repeat(900)))
            .collect();
        let change = after(&text("one"), &text(&long)).unwrap();
        assert!(change.chars().count() <= MAX_CHANGE_CHARS);
        assert!(change.contains("line 0"));
    }
}
