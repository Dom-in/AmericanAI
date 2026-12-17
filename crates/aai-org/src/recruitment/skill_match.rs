//! Scoring how well an employee's skills cover a set of required skills.
//!
//! Deterministic and model-free. Skill names are compared in normalised form
//! ([`normalize_skill_name`]): case, punctuation and spacing do not matter, but
//! there is deliberately no fuzzy or synonym matching - a false "we already
//! have someone" is worse than an occasional duplicate hire, which the
//! approval step can still catch.

use crate::model::{Skill, normalize_skill_name};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// Minimum [`SkillMatch::score`] for an existing employee to be suggested
/// instead of a new hire (in addition to having every required skill).
pub const USE_EXISTING_MIN_SCORE: f64 = 0.8;

/// Result of comparing required skills with the skills someone has.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SkillMatch {
    /// Level-weighted fit in `0.0..=1.0`.
    ///
    /// Each required skill weighs as much as its required level (a level-5
    /// requirement matters more than a level-1 one) and earns
    /// `min(have, required) / required` of that weight: full credit at or
    /// above the required level, proportional credit below it, none when the
    /// skill is absent.
    pub score: f64,
    /// Fraction of required skills the person has at any level, `0.0..=1.0`.
    pub coverage: f64,
    /// Required skills the person does not have at all (as written in the request).
    pub missing: Vec<String>,
    /// Required skills the person has, but below the required level.
    pub below_level: Vec<String>,
}

impl SkillMatch {
    /// Whether this person can stand in for a new hire: they have every
    /// required skill and the weighted score reaches [`USE_EXISTING_MIN_SCORE`].
    pub fn covers_requirements(&self) -> bool {
        self.missing.is_empty() && self.coverage > 0.0 && self.score >= USE_EXISTING_MIN_SCORE
    }
}

/// Compare `required` against `have`.
///
/// Levels are clamped to the valid 1-5 range and a skill required twice counts
/// once (at its highest level). With no required skills there is nothing to
/// match, so the result is a zero score that never "covers" anything.
pub fn match_skills(required: &[Skill], have: &[Skill]) -> SkillMatch {
    let clamp = |level: u8| level.clamp(Skill::MIN_LEVEL, Skill::MAX_LEVEL);
    let mut have_levels: HashMap<String, u8> = HashMap::new();
    for skill in have {
        let level = have_levels.entry(skill.key()).or_insert(0);
        *level = (*level).max(clamp(skill.level));
    }

    // De-duplicate requirements, keeping first-seen order and the highest level.
    let mut wanted: Vec<(String, &str, u8)> = Vec::new();
    for skill in required {
        let key = normalize_skill_name(&skill.name);
        if key.is_empty() {
            continue;
        }
        match wanted.iter_mut().find(|(k, _, _)| *k == key) {
            Some(entry) => entry.2 = entry.2.max(clamp(skill.level)),
            None => wanted.push((key, skill.name.trim(), clamp(skill.level))),
        }
    }
    if wanted.is_empty() {
        return SkillMatch {
            score: 0.0,
            coverage: 0.0,
            missing: Vec::new(),
            below_level: Vec::new(),
        };
    }

    let mut total_weight = 0.0;
    let mut earned = 0.0;
    let mut matched = 0usize;
    let mut missing = Vec::new();
    let mut below_level = Vec::new();
    for (key, name, required_level) in &wanted {
        let weight = f64::from(*required_level);
        total_weight += weight;
        match have_levels.get(key) {
            Some(&level) => {
                matched += 1;
                // weight * (min(have, required) / required), and weight == required.
                earned += f64::from(level.min(*required_level));
                if level < *required_level {
                    below_level.push((*name).to_string());
                }
            }
            None => missing.push((*name).to_string()),
        }
    }
    SkillMatch {
        score: earned / total_weight,
        coverage: matched as f64 / wanted.len() as f64,
        missing,
        below_level,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn skills(list: &[(&str, u8)]) -> Vec<Skill> {
        list.iter().map(|(n, l)| Skill::new(*n, *l)).collect()
    }

    fn approx(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }

    #[test]
    fn exact_and_higher_levels_score_one() {
        let required = skills(&[("Rust", 4), ("SQL", 3)]);
        let m = match_skills(&required, &skills(&[("Rust", 4), ("SQL", 5), ("Go", 2)]));
        assert!(approx(m.score, 1.0));
        assert!(approx(m.coverage, 1.0));
        assert!(m.missing.is_empty() && m.below_level.is_empty());
        assert!(m.covers_requirements());
    }

    #[test]
    fn names_match_regardless_of_case_and_punctuation() {
        let m = match_skills(
            &skills(&[("Async Programming", 3)]),
            &skills(&[("  async-programming ", 3)]),
        );
        assert!(approx(m.score, 1.0));
        let m = match_skills(&skills(&[("C++", 3)]), &skills(&[("C", 5), ("C#", 5)]));
        assert!(approx(m.score, 0.0), "C and C# are not C++");
    }

    #[test]
    fn missing_skills_reduce_score_by_their_level_weight() {
        // Weights 5 and 1: missing the level-1 skill costs 1/6, missing the level-5 skill costs 5/6.
        let required = skills(&[("Rust", 5), ("Git", 1)]);
        let without_git = match_skills(&required, &skills(&[("Rust", 5)]));
        assert!(approx(without_git.score, 5.0 / 6.0));
        assert!(approx(without_git.coverage, 0.5));
        assert_eq!(without_git.missing, vec!["Git".to_string()]);
        // A high score does not help: a required skill is missing entirely.
        assert!(without_git.score >= USE_EXISTING_MIN_SCORE);
        assert!(!without_git.covers_requirements());

        let without_rust = match_skills(&required, &skills(&[("Git", 5)]));
        assert!(approx(without_rust.score, 1.0 / 6.0));
    }

    #[test]
    fn lower_levels_earn_proportional_credit() {
        // Required 5, have 3: earns 3 of 5. Required 5, have 5: earns 5 of 5. Total 8 / 10.
        let required = skills(&[("Rust", 5), ("SQL", 5)]);
        let m = match_skills(&required, &skills(&[("Rust", 3), ("SQL", 5)]));
        assert!(approx(m.score, 0.8));
        assert!(approx(m.coverage, 1.0));
        assert_eq!(m.below_level, vec!["Rust".to_string()]);
        assert!(m.covers_requirements(), "0.8 is exactly the threshold");

        let weaker = match_skills(&required, &skills(&[("Rust", 2), ("SQL", 5)]));
        assert!(approx(weaker.score, 0.7));
        assert!(!weaker.covers_requirements());
    }

    #[test]
    fn nothing_required_never_covers() {
        let m = match_skills(&[], &skills(&[("Rust", 5)]));
        assert!(approx(m.score, 0.0) && approx(m.coverage, 0.0));
        assert!(!m.covers_requirements());
        let blank = match_skills(&skills(&[("  ", 3)]), &skills(&[("Rust", 5)]));
        assert!(!blank.covers_requirements());
    }

    #[test]
    fn duplicate_requirements_count_once_at_the_highest_level() {
        let m = match_skills(
            &skills(&[("Rust", 2), ("rust", 4)]),
            &skills(&[("Rust", 2)]),
        );
        assert!(approx(m.score, 0.5));
        assert!(approx(m.coverage, 1.0));
    }

    #[test]
    fn out_of_range_levels_are_clamped() {
        let m = match_skills(&skills(&[("Rust", 9)]), &skills(&[("Rust", 5)]));
        assert!(approx(m.score, 1.0));
        let m = match_skills(&skills(&[("Rust", 0)]), &skills(&[("Rust", 1)]));
        assert!(approx(m.score, 1.0));
    }

    #[test]
    fn score_is_always_within_bounds() {
        let required = skills(&[("A", 1), ("B", 3), ("C", 5)]);
        for have in [
            skills(&[]),
            skills(&[("A", 5)]),
            skills(&[("B", 1), ("C", 1)]),
            skills(&[("A", 5), ("B", 5), ("C", 5)]),
        ] {
            let m = match_skills(&required, &have);
            assert!((0.0..=1.0).contains(&m.score) && (0.0..=1.0).contains(&m.coverage));
        }
    }
}
