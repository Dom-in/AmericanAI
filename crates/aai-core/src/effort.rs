//! How hard a model thinks: the levels and how one is fitted to a model.
//! Which model has which levels is known by `aai-gateway` (and, for vendor
//! programs, `aai-extagent`), never here.

use serde::{Deserialize, Serialize};

/// A level, weakest first. The names are the providers' own wire names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Effort {
    Minimal,
    Low,
    Medium,
    High,
    Xhigh,
    Max,
}

use Effort::{High, Low, Max, Medium, Minimal, Xhigh};

impl Effort {
    pub const ALL: [Self; 6] = [Minimal, Low, Medium, High, Xhigh, Max];

    pub fn as_str(self) -> &'static str {
        match self {
            Minimal => "minimal",
            Low => "low",
            Medium => "medium",
            High => "high",
            Xhigh => "xhigh",
            Max => "max",
        }
    }

    /// A provider's level name; `None` for anything else (`none` included:
    /// switching thinking off is not a level).
    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|e| e.as_str() == s)
    }
}

impl std::fmt::Display for Effort {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// The levels one model accepts. Never empty.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct EffortSupport {
    /// Weakest first, without duplicates.
    pub levels: Vec<Effort>,
    /// What the provider uses when no level is sent, when it says so.
    pub default: Option<Effort>,
}

impl EffortSupport {
    /// `None` when there are no levels. A default outside them is left out.
    pub fn new(levels: impl IntoIterator<Item = Effort>, default: Option<Effort>) -> Option<Self> {
        let mut levels: Vec<Effort> = levels.into_iter().collect();
        levels.sort_unstable();
        levels.dedup();
        (!levels.is_empty()).then(|| Self {
            default: default.filter(|d| levels.contains(d)),
            levels,
        })
    }
}

/// What was asked for and what the model was sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct EffortUse {
    pub asked: Effort,
    /// `None`: the model has no such setting, so nothing was sent.
    pub used: Option<Effort>,
}

impl EffortUse {
    pub fn changed(&self) -> bool {
        self.used != Some(self.asked)
    }
}

/// Map `asked` to what a model accepts: the same level, else the next lower
/// one (never more thinking, and cost, than asked), else its lowest.
pub fn fit(asked: Effort, levels: &[Effort]) -> Option<Effort> {
    levels
        .iter()
        .copied()
        .filter(|l| *l <= asked)
        .max()
        .or_else(|| levels.iter().copied().min())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn names_are_the_wire_names() {
        for e in Effort::ALL {
            assert_eq!(json!(e), json!(e.as_str()));
            assert_eq!(Effort::parse(e.as_str()), Some(e));
        }
        for other in ["none", "ultra", "default", "High", ""] {
            assert_eq!(Effort::parse(other), None, "{other}");
        }
    }

    #[test]
    fn a_missing_level_becomes_the_next_lower_one() {
        assert_eq!(fit(High, &[Low, Medium, High]), Some(High));
        assert_eq!(fit(Max, &[Low, Medium, High]), Some(High));
        assert_eq!(fit(Xhigh, &[Low, High, Max]), Some(High));
        assert_eq!(fit(Medium, &[Low, High, Max]), Some(Low));
        // Nothing at or below it: the weakest, not the model's default.
        assert_eq!(fit(Minimal, &[Low, High]), Some(Low));
        assert_eq!(fit(High, &[]), None);
        assert!(
            EffortUse {
                asked: High,
                used: None
            }
            .changed()
        );
    }
}
