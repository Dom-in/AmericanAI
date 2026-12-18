//! What each position in the company requires of a model.
//!
//! Defaults (owner-editable within floors):
//!
//! | Position   | Minimum tier                          | Structured output | Context |
//! |------------|---------------------------------------|-------------------|---------|
//! | CEO        | Frontier (Strong if the owner allows)  | required          | 64k     |
//! | Director   | Strong                                | required          | 32k     |
//! | Manager    | Standard                              | -                 | 32k     |
//! | Specialist | any                                   | -                 | -       |
//!
//! Anyone who uses tools needs a model the catalogue reports as tool-capable.
//! Floors the owner cannot go below: a CEO needs at least Strong; a director
//! or manager at least Standard. Boss positions never accept "any".

use crate::tier::Tier;
use crate::{StaffingError, StaffingResult};
use serde::{Deserialize, Serialize};
use std::fmt;

/// A position in the hierarchy. Same strings as `aai_org::RoleKind`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Position {
    Ceo,
    Director,
    Manager,
    Specialist,
}

impl Position {
    pub const ALL: [Position; 4] = [
        Position::Ceo,
        Position::Director,
        Position::Manager,
        Position::Specialist,
    ];

    /// Seniority: higher outranks lower (same as `aai_org::RoleKind::rank`).
    pub fn rank(self) -> u8 {
        match self {
            Position::Ceo => 3,
            Position::Director => 2,
            Position::Manager => 1,
            Position::Specialist => 0,
        }
    }

    /// CEO, director and manager lead others.
    pub fn is_boss(self) -> bool {
        self != Position::Specialist
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Position::Ceo => "ceo",
            Position::Director => "director",
            Position::Manager => "manager",
            Position::Specialist => "specialist",
        }
    }

    /// Parse `aai_org::RoleKind::as_str()` output.
    pub fn parse(s: &str) -> Option<Position> {
        Position::ALL.into_iter().find(|p| p.as_str() == s)
    }

    /// The lowest minimum tier the owner may set for this position.
    pub fn floor(self) -> Tier {
        match self {
            Position::Ceo => Tier::Strong,
            Position::Director | Position::Manager => Tier::Standard,
            Position::Specialist => Tier::Unrated,
        }
    }
}

impl fmt::Display for Position {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Requirements for one position.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PositionRule {
    /// `unrated` means any model, rated or not (specialists only).
    pub min_tier: Tier,
    /// An employee who uses tools needs a model reported as tool-capable.
    pub require_tools_when_used: bool,
    /// Planners need structured output (plans are parsed, not read).
    pub require_structured_output: bool,
    /// Minimum reported context window, in tokens.
    pub min_context_window: Option<u32>,
}

impl PositionRule {
    fn new(min_tier: Tier, structured: bool, ctx: Option<u32>) -> Self {
        Self {
            min_tier,
            require_tools_when_used: true,
            require_structured_output: structured,
            min_context_window: ctx,
        }
    }
}

/// Requirements for every position. Stored as one JSON document.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Requirements {
    pub ceo: PositionRule,
    pub director: PositionRule,
    pub manager: PositionRule,
    pub specialist: PositionRule,
    /// The owner allows a Strong model as CEO when no Frontier one is wanted.
    #[serde(default)]
    pub ceo_accepts_strong: bool,
}

/// Largest context window a rule may demand (guards against typos).
pub const MAX_CONTEXT_REQUIREMENT: u32 = 10_000_000;

impl Default for Requirements {
    fn default() -> Self {
        Self {
            ceo: PositionRule::new(Tier::Frontier, true, Some(64_000)),
            director: PositionRule::new(Tier::Strong, true, Some(32_000)),
            manager: PositionRule::new(Tier::Standard, false, Some(32_000)),
            specialist: PositionRule::new(Tier::Unrated, false, None),
            ceo_accepts_strong: false,
        }
    }
}

impl Requirements {
    pub fn rule(&self, p: Position) -> &PositionRule {
        match p {
            Position::Ceo => &self.ceo,
            Position::Director => &self.director,
            Position::Manager => &self.manager,
            Position::Specialist => &self.specialist,
        }
    }

    /// The minimum tier in force, after the CEO "Strong allowed" switch.
    pub fn min_tier(&self, p: Position) -> Tier {
        let min = self.rule(p).min_tier;
        if p == Position::Ceo && self.ceo_accepts_strong && min == Tier::Frontier {
            Tier::Strong
        } else {
            min
        }
    }

    /// Reject requirements below a position's floor or with absurd values.
    pub fn validate(&self) -> StaffingResult<()> {
        for p in Position::ALL {
            let rule = self.rule(p);
            if p.is_boss() && rule.min_tier == Tier::Unrated {
                return Err(StaffingError::Invalid(format!(
                    "a {p} position cannot accept any model: choose a minimum tier"
                )));
            }
            if !rule.min_tier.at_least(p.floor()) {
                return Err(StaffingError::Invalid(format!(
                    "a {p} needs at least a {} model; {} is below that",
                    p.floor().label(),
                    rule.min_tier.label()
                )));
            }
            if let Some(ctx) = rule.min_context_window
                && (ctx == 0 || ctx > MAX_CONTEXT_REQUIREMENT)
            {
                return Err(StaffingError::Invalid(format!(
                    "the {p} context requirement must be between 1 and {MAX_CONTEXT_REQUIREMENT} tokens"
                )));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_follow_the_owner_rules() {
        let r = Requirements::default();
        r.validate().unwrap();
        assert_eq!(r.min_tier(Position::Ceo), Tier::Frontier);
        assert_eq!(r.min_tier(Position::Director), Tier::Strong);
        assert_eq!(r.min_tier(Position::Manager), Tier::Standard);
        assert_eq!(r.min_tier(Position::Specialist), Tier::Unrated);
        let allowed = Requirements {
            ceo_accepts_strong: true,
            ..r
        };
        assert_eq!(allowed.min_tier(Position::Ceo), Tier::Strong);
    }

    #[test]
    fn floors_cannot_be_lowered() {
        let mut r = Requirements::default();
        r.ceo.min_tier = Tier::Standard;
        assert!(r.validate().is_err());
        let mut r = Requirements::default();
        r.manager.min_tier = Tier::Light;
        assert!(r.validate().is_err());
        let mut r = Requirements::default();
        r.director.min_tier = Tier::Unrated;
        assert!(r.validate().is_err());
        let mut r = Requirements::default();
        r.specialist.min_context_window = Some(0);
        assert!(r.validate().is_err());
        let mut r = Requirements::default();
        r.director.min_tier = Tier::Standard;
        r.validate().unwrap();
    }

    #[test]
    fn position_strings_match_role_kind() {
        for p in Position::ALL {
            assert_eq!(serde_json::to_value(p).unwrap(), p.as_str());
            assert_eq!(Position::parse(p.as_str()), Some(p));
        }
    }
}
