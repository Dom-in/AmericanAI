//! The least capable model a job may run on.
//!
//! Names and strings match `aai_staffing::Tier` (minus `Unrated`, which is
//! never an acceptable minimum for a job): `aai_staffing::Tier::parse(
//! min.as_str())` converts one into the other without this crate depending
//! on aai-staffing.

use serde::{Deserialize, Serialize};
use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MinTier {
    Frontier,
    Strong,
    Standard,
    Light,
}

impl MinTier {
    pub const ALL: [MinTier; 4] = [
        MinTier::Frontier,
        MinTier::Strong,
        MinTier::Standard,
        MinTier::Light,
    ];

    /// Same strings as `aai_staffing::Tier::as_str`.
    pub fn as_str(self) -> &'static str {
        match self {
            MinTier::Frontier => "frontier",
            MinTier::Strong => "strong",
            MinTier::Standard => "standard",
            MinTier::Light => "light",
        }
    }

    pub fn parse(s: &str) -> Option<MinTier> {
        MinTier::ALL.into_iter().find(|t| t.as_str() == s)
    }

    pub fn label(self) -> &'static str {
        match self {
            MinTier::Frontier => "Frontier",
            MinTier::Strong => "Strong",
            MinTier::Standard => "Standard",
            MinTier::Light => "Light",
        }
    }

    /// Higher is more capable (same ranks as `aai_staffing::Tier::rank`).
    pub fn rank(self) -> u8 {
        match self {
            MinTier::Frontier => 4,
            MinTier::Strong => 3,
            MinTier::Standard => 2,
            MinTier::Light => 1,
        }
    }

    /// The `ModelPolicy::preferred_tier` (1-5) for a new hire.
    pub fn preferred_tier(self) -> u8 {
        self.rank() + 1
    }
}

impl fmt::Display for MinTier {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strings_round_trip_and_ranks_are_ordered() {
        for t in MinTier::ALL {
            assert_eq!(MinTier::parse(t.as_str()), Some(t));
            assert_eq!(
                serde_json::to_string(&t).unwrap(),
                format!("\"{}\"", t.as_str())
            );
        }
        assert_eq!(MinTier::parse("unrated"), None);
        let ranks: Vec<u8> = MinTier::ALL.iter().map(|t| t.rank()).collect();
        assert_eq!(ranks, vec![4, 3, 2, 1]);
        assert!(
            MinTier::ALL
                .iter()
                .all(|t| (1..=5).contains(&t.preferred_tier()))
        );
    }
}
