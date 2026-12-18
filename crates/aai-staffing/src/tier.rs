//! Model tiers: the owner's rating of how much responsibility a model can carry.
//!
//! A tier is set by a person. Nothing in this crate assigns one by itself:
//! [`crate::suggest`] only proposes a tier, labelled with where the proposal
//! came from, and the owner accepts or changes it. A model nobody has rated
//! is [`Tier::Unrated`], and an unrated model cannot fill a boss position
//! unless the owner overrides that for one employee.

use crate::facts::ModelKey;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Tier {
    /// The most capable models the owner has. Default requirement for a CEO.
    Frontier,
    /// Reliable for leading a department.
    Strong,
    /// Reliable for managing a team and everyday work.
    Standard,
    /// Small or cheap models: fine for narrow specialist work only.
    Light,
    /// Nobody has rated it. Never fills a boss position without an override.
    Unrated,
}

impl Tier {
    pub const ALL: [Tier; 5] = [
        Tier::Frontier,
        Tier::Strong,
        Tier::Standard,
        Tier::Light,
        Tier::Unrated,
    ];

    /// Higher is more capable; `None` for [`Tier::Unrated`], which has no rank.
    pub fn rank(self) -> Option<u8> {
        match self {
            Tier::Frontier => Some(4),
            Tier::Strong => Some(3),
            Tier::Standard => Some(2),
            Tier::Light => Some(1),
            Tier::Unrated => None,
        }
    }

    /// Whether a model of this tier satisfies a requirement of `min`.
    /// A minimum of `Unrated` means "any model, rated or not"; an unrated
    /// model satisfies no other minimum.
    pub fn at_least(self, min: Tier) -> bool {
        match (self.rank(), min.rank()) {
            (_, None) => true,
            (Some(have), Some(need)) => have >= need,
            (None, Some(_)) => false,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Tier::Frontier => "frontier",
            Tier::Strong => "strong",
            Tier::Standard => "standard",
            Tier::Light => "light",
            Tier::Unrated => "unrated",
        }
    }

    pub fn parse(s: &str) -> Option<Tier> {
        Tier::ALL.into_iter().find(|t| t.as_str() == s)
    }

    /// Plain-language label for the UI.
    pub fn label(self) -> &'static str {
        match self {
            Tier::Frontier => "Frontier",
            Tier::Strong => "Strong",
            Tier::Standard => "Standard",
            Tier::Light => "Light",
            Tier::Unrated => "Unrated",
        }
    }
}

impl fmt::Display for Tier {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A tier the owner set, with who set it and why.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TierAssignment {
    pub model: ModelKey,
    pub tier: Tier,
    /// User id of the person who set it.
    pub set_by: String,
    /// Session id the change was made in.
    pub session_id: String,
    pub note: String,
    pub set_at: DateTime<Utc>,
}

/// One change of a model's tier, from the append-only log.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TierChange {
    pub model: ModelKey,
    /// `None` when the model had no tier before (it was unrated).
    pub old_tier: Option<Tier>,
    pub new_tier: Tier,
    pub set_by: String,
    pub session_id: String,
    pub note: String,
    pub set_at: DateTime<Utc>,
}

/// The tiers in force: everything the owner rated; every other model is
/// [`Tier::Unrated`].
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TierBook {
    tiers: HashMap<ModelKey, Tier>,
}

impl TierBook {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn from_assignments<'a>(rows: impl IntoIterator<Item = &'a TierAssignment>) -> Self {
        let mut book = Self::new();
        for row in rows {
            book.set(row.model.clone(), row.tier);
        }
        book
    }

    pub fn set(&mut self, model: ModelKey, tier: Tier) {
        if tier == Tier::Unrated {
            self.tiers.remove(&model);
        } else {
            self.tiers.insert(model, tier);
        }
    }

    pub fn tier_of(&self, model: &ModelKey) -> Tier {
        self.tiers.get(model).copied().unwrap_or(Tier::Unrated)
    }

    pub fn len(&self) -> usize {
        self.tiers.len()
    }

    pub fn is_empty(&self) -> bool {
        self.tiers.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ordering_and_unrated() {
        assert!(Tier::Frontier.at_least(Tier::Strong));
        assert!(Tier::Strong.at_least(Tier::Strong));
        assert!(!Tier::Standard.at_least(Tier::Strong));
        assert!(!Tier::Unrated.at_least(Tier::Light));
        assert!(Tier::Unrated.at_least(Tier::Unrated));
        assert!(Tier::Light.at_least(Tier::Unrated));
    }

    #[test]
    fn strings_match_serde() {
        for t in Tier::ALL {
            assert_eq!(serde_json::to_value(t).unwrap(), t.as_str());
            assert_eq!(Tier::parse(t.as_str()), Some(t));
        }
        assert_eq!(Tier::parse("great"), None);
    }

    #[test]
    fn unknown_model_is_unrated() {
        let mut book = TierBook::new();
        let k = ModelKey::new("p", "m");
        assert_eq!(book.tier_of(&k), Tier::Unrated);
        book.set(k.clone(), Tier::Strong);
        assert_eq!(book.tier_of(&k), Tier::Strong);
        book.set(k.clone(), Tier::Unrated);
        assert!(book.is_empty());
    }
}
