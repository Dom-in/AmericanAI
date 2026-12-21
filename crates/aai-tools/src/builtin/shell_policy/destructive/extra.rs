//! The owner's extra "always ask" patterns, and the shared handle the shell
//! tool reads them from.
//!
//! An extra pattern can only make the guard ask about more commands. It
//! cannot exempt anything: the built-in rules run first and are not
//! configurable. A pattern is a program followed by words that must appear
//! after it, in order (other words may sit between them): `terraform destroy`
//! matches `terraform -chdir=infra destroy -auto-approve`. `*` stands for any
//! one word. Words compare without case, and the program by its name only
//! (`C:\tools\kubectl.exe` is `kubectl`). The command is checked after
//! wrappers and aliases are followed, like every built-in rule.

use super::rules::program_name;
use serde::Serialize;
use std::sync::{Arc, PoisonError, RwLock};

/// At most this many extra patterns.
pub const MAX_PATTERNS: usize = 50;
/// At most this many words in one pattern.
pub const MAX_WORDS: usize = 8;
/// At most this many characters in one word.
pub const MAX_WORD_CHARS: usize = 64;

/// A validated extra pattern.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ExtraPattern {
    /// The pattern as stored and shown: words joined by one space.
    pub text: String,
    program: String,
    words: Vec<String>,
}

/// Why a pattern was not accepted.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PatternError {
    #[error("a pattern needs at least a program name")]
    Empty,
    #[error("a pattern must start with a program name, not `*`")]
    WildcardProgram,
    #[error("a pattern has at most {MAX_WORDS} words")]
    TooManyWords,
    #[error("each word of a pattern has at most {MAX_WORD_CHARS} characters")]
    WordTooLong,
    #[error("a pattern cannot contain control characters")]
    Control,
    #[error("at most {MAX_PATTERNS} extra patterns")]
    TooMany,
}

impl ExtraPattern {
    pub fn parse(text: &str) -> Result<Self, PatternError> {
        if text.chars().any(char::is_control) {
            return Err(PatternError::Control);
        }
        let words: Vec<String> = text.split_whitespace().map(str::to_lowercase).collect();
        let Some(first) = words.first() else {
            return Err(PatternError::Empty);
        };
        if words.len() > MAX_WORDS {
            return Err(PatternError::TooManyWords);
        }
        if words.iter().any(|w| w.chars().count() > MAX_WORD_CHARS) {
            return Err(PatternError::WordTooLong);
        }
        if first == "*" {
            return Err(PatternError::WildcardProgram);
        }
        let program = program_name(first);
        if program.is_empty() {
            return Err(PatternError::Empty);
        }
        Ok(Self {
            text: words.join(" "),
            program,
            words: words[1..].to_vec(),
        })
    }

    /// Whether the command `name` (already a program name) with `args`
    /// (lowercase) matches.
    pub(crate) fn matches(&self, name: &str, args: &[String]) -> bool {
        if name != self.program {
            return false;
        }
        let mut rest = args.iter();
        self.words
            .iter()
            .all(|w| rest.by_ref().any(|a| w == "*" || a == w))
    }
}

/// Parse a list of patterns: blanks dropped, duplicates merged, order kept.
pub fn parse_patterns(texts: &[String]) -> Result<Vec<ExtraPattern>, PatternError> {
    let mut out: Vec<ExtraPattern> = Vec::new();
    for t in texts {
        if t.trim().is_empty() {
            continue;
        }
        let p = ExtraPattern::parse(t)?;
        if !out.iter().any(|o| o.text == p.text) {
            out.push(p);
        }
    }
    if out.len() > MAX_PATTERNS {
        return Err(PatternError::TooMany);
    }
    Ok(out)
}

/// The extra patterns in force, shared between the shell tool and the app's
/// settings. Cloning shares the same list.
#[derive(Debug, Clone, Default)]
pub struct GuardExtras(Arc<RwLock<Arc<Vec<ExtraPattern>>>>);

impl GuardExtras {
    pub fn get(&self) -> Arc<Vec<ExtraPattern>> {
        self.0
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    pub fn set(&self, patterns: Vec<ExtraPattern>) {
        *self.0.write().unwrap_or_else(PoisonError::into_inner) = Arc::new(patterns);
    }
}
