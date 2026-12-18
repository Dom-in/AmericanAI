//! Read de-duplication.
//!
//! Agents often re-read the same file. Within one run, a repeat read of the
//! same path and range with the same content can be answered with a short
//! "unchanged since turn N" note instead of the content again. A write to a
//! path forgets it, so the next read always returns content.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// A byte or line range, as the read tool defines it. `None` = whole file.
pub type ReadRange = Option<(u64, u64)>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum ReadOutcome {
    /// Not read before in this run: send the content.
    First,
    /// Read before but the content differs: send the content.
    Changed { previous_turn: u32 },
    /// Same content as the read at `since_turn`: the note can replace it.
    Unchanged { since_turn: u32 },
}

impl ReadOutcome {
    /// The replacement text for an unchanged read.
    pub fn note(&self, path: &str) -> Option<String> {
        match self {
            Self::Unchanged { since_turn } => Some(format!(
                "[{path} is unchanged since turn {since_turn}; its content is in that turn's result.]"
            )),
            _ => None,
        }
    }
}

/// 128-bit content fingerprint (two FNV-1a variants) plus length. Not
/// cryptographic; a per-run cache key, where a collision would need two
/// different same-length contents of one file within one run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ContentHash {
    pub a: u64,
    pub b: u64,
    pub len: u64,
}

pub fn content_hash(bytes: &[u8]) -> ContentHash {
    let mut a: u64 = 0xcbf2_9ce4_8422_2325;
    let mut b: u64 = 0x6c62_272e_07bb_0142;
    for &x in bytes {
        a = (a ^ u64::from(x)).wrapping_mul(0x0000_0100_0000_01b3);
        b = (b ^ u64::from(x.rotate_left(3))).wrapping_mul(0x0000_0100_0000_01b3 ^ 0x9e37);
    }
    ContentHash {
        a,
        b,
        len: bytes.len() as u64,
    }
}

/// Same spelling for the same file: forward slashes, no `./` segments, no
/// trailing slash. Case is kept (paths can be case-sensitive).
pub fn normalise_path(p: &str) -> String {
    let p = p.replace('\\', "/");
    let parts: Vec<&str> = p
        .split('/')
        .filter(|s| !s.is_empty() && *s != ".")
        .collect();
    let lead = if p.starts_with('/') { "/" } else { "" };
    format!("{lead}{}", parts.join("/"))
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ReadTracker {
    seen: HashMap<String, Vec<(ReadRange, ContentHash, u32)>>,
}

impl ReadTracker {
    pub fn new() -> Self {
        Self::default()
    }

    /// Records a read at `turn` and says whether it repeats an earlier one.
    pub fn record(
        &mut self,
        path: &str,
        range: ReadRange,
        content: &[u8],
        turn: u32,
    ) -> ReadOutcome {
        let hash = content_hash(content);
        let reads = self.seen.entry(normalise_path(path)).or_default();
        match reads.iter_mut().find(|(r, _, _)| *r == range) {
            Some((_, h, t)) if *h == hash => ReadOutcome::Unchanged { since_turn: *t },
            Some((_, h, t)) => {
                let previous_turn = *t;
                *h = hash;
                *t = turn;
                ReadOutcome::Changed { previous_turn }
            }
            None => {
                reads.push((range, hash, turn));
                ReadOutcome::First
            }
        }
    }

    /// Forget a path after the run (or anyone) writes to it.
    pub fn invalidate(&mut self, path: &str) {
        self.seen.remove(&normalise_path(path));
    }

    /// Forget everything, e.g. when earlier turns were compacted away and the
    /// turn a note would point to is no longer in the request.
    pub fn clear(&mut self) {
        self.seen.clear();
    }

    /// Forget reads recorded before `turn` (their results were summarised).
    pub fn forget_before(&mut self, turn: u32) {
        for reads in self.seen.values_mut() {
            reads.retain(|(_, _, t)| *t >= turn);
        }
        self.seen.retain(|_, v| !v.is_empty());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeat_read_is_unchanged_since_first_turn() {
        let mut t = ReadTracker::new();
        assert_eq!(t.record("src/a.rs", None, b"x", 1), ReadOutcome::First);
        assert_eq!(
            t.record("./src\\a.rs", None, b"x", 4),
            ReadOutcome::Unchanged { since_turn: 1 }
        );
        assert!(
            t.record("src/a.rs", None, b"x", 5)
                .note("src/a.rs")
                .unwrap()
                .contains("turn 1")
        );
    }

    #[test]
    fn changed_content_and_other_ranges_are_sent() {
        let mut t = ReadTracker::new();
        t.record("a", Some((1, 10)), b"one", 1);
        assert_eq!(t.record("a", Some((11, 20)), b"one", 2), ReadOutcome::First);
        assert_eq!(
            t.record("a", Some((1, 10)), b"two", 3),
            ReadOutcome::Changed { previous_turn: 1 }
        );
        assert_eq!(
            t.record("a", Some((1, 10)), b"two", 4),
            ReadOutcome::Unchanged { since_turn: 3 }
        );
    }

    #[test]
    fn writes_and_compaction_forget_reads() {
        let mut t = ReadTracker::new();
        t.record("a", None, b"x", 1);
        t.invalidate("./a");
        assert_eq!(t.record("a", None, b"x", 2), ReadOutcome::First);
        t.forget_before(3);
        assert_eq!(t.record("a", None, b"x", 3), ReadOutcome::First);
    }

    #[test]
    fn hash_distinguishes_small_edits() {
        assert_ne!(content_hash(b"abc"), content_hash(b"abd"));
        assert_ne!(content_hash(b"ab"), content_hash(b"ba"));
        assert_eq!(content_hash(b"same"), content_hash(b"same"));
    }
}
