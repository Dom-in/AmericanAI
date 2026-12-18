//! Skills with levels. Same JSON shape (`{"name", "level"}`) and the same
//! name normalisation as `aai_org::Skill`, so a profile's skills become an
//! employee's skills unchanged.

use serde::{Deserialize, Serialize};

/// A named skill with a proficiency level from 1 (novice) to 5 (expert).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JobSkill {
    pub name: String,
    pub level: u8,
}

impl JobSkill {
    pub const MIN_LEVEL: u8 = 1;
    pub const MAX_LEVEL: u8 = 5;

    pub fn new(name: impl Into<String>, level: u8) -> Self {
        Self {
            name: name.into(),
            level,
        }
    }

    /// Normalised name used to compare skills.
    pub fn key(&self) -> String {
        normalize_name(&self.name)
    }
}

/// Lower-case words separated by single spaces. Punctuation separates
/// words, except `+` and `#` ("C++", "C#"). Same as
/// `aai_org::model::normalize_skill_name`.
pub fn normalize_name(name: &str) -> String {
    let mapped: String = name
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '+' || c == '#' {
                c
            } else {
                ' '
            }
        })
        .flat_map(char::to_lowercase)
        .collect();
    mapped.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_normalise() {
        assert_eq!(normalize_name("  Rust   Programming! "), "rust programming");
        assert_eq!(normalize_name("UI/UX-Design"), "ui ux design");
        assert_ne!(normalize_name("C"), normalize_name("C++"));
    }
}
