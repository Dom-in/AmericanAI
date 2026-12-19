//! Which jobs fit a piece of work: deterministic, keyword and skill based,
//! no model calls. The same text and skills always give the same ranking.
//!
//! Points (internally integers, so rankings never wobble on float noise):
//!
//! | Evidence                                                  | Points |
//! |-----------------------------------------------------------|--------|
//! | a required skill the profile has (by normalised name)      | 3 + level/5 |
//! | a required skill that appears in a profile skill or keyword | 1.5 |
//! | the job title appears in the text ("reverse engineer")     | 3   |
//! | a multi-word keyword appears in the text                   | 2   |
//! | a single-word keyword appears in the text                  | 1   |
//! | a profile skill name appears in the text                   | 1.5 |
//!
//! Text matching is by whole words, case and punctuation ignored; a keyword
//! word ending in `*` matches any word that starts with it, and the last word
//! of a title or skill matches as a prefix ("engineer" in "engineering").

use crate::builtin::builtin_profiles;
use crate::profile::JobProfile;
use crate::skill::normalize_name as normalize_skill_name;
use serde::{Deserialize, Serialize};

/// A match at or above this score is strong enough for the planner or the
/// assistant to propose hiring for it: two independent single-word clues, a
/// multi-word phrase, or a required skill the profile has.
pub const PROPOSE_MIN_SCORE: f64 = 2.0;

/// How well one profile fits the work, and why.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProfileMatch {
    pub profile_id: String,
    pub title: String,
    pub score: f64,
    /// Required skills the profile has.
    pub matched_skills: Vec<String>,
    /// Required skills the profile does not have (as given).
    pub missing_skills: Vec<String>,
    /// Plain-language reasons, strongest first.
    pub reasons: Vec<String>,
}

impl ProfileMatch {
    /// Strong enough to propose a hire ([`PROPOSE_MIN_SCORE`]).
    pub fn worth_proposing(&self) -> bool {
        self.score >= PROPOSE_MIN_SCORE
    }
}

/// Rank the built-in profiles for a task.
pub fn matching_profiles(task: &str, required_skills: &[String]) -> Vec<ProfileMatch> {
    matching_profiles_in(&builtin_profiles(), task, required_skills)
}

/// Rank `profiles` (e.g. built-in plus the owner's custom ones) for a task.
/// Profiles with no evidence at all are left out. Ties go to the profile
/// earlier in `profiles`.
pub fn matching_profiles_in(
    profiles: &[JobProfile],
    task: &str,
    required_skills: &[String],
) -> Vec<ProfileMatch> {
    let words = tokenize(task);
    let mut out: Vec<(u32, usize, ProfileMatch)> = profiles
        .iter()
        .enumerate()
        .filter_map(|(i, p)| {
            let (points, m) = score(p, &words, required_skills);
            (points > 0).then_some((points, i, m))
        })
        .collect();
    out.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    out.into_iter().map(|(_, _, m)| m).collect()
}

/// Lower-case words; anything but letters, digits, `+` and `#` separates.
fn tokenize(text: &str) -> Vec<String> {
    normalize_skill_name(text)
        .split(' ')
        .filter(|w| !w.is_empty())
        .map(str::to_string)
        .collect()
}

/// A pattern word: exact, or a prefix when written with a trailing `*`.
fn word_matches(pattern: &str, word: &str) -> bool {
    match pattern.strip_suffix('*') {
        Some(stem) => word.starts_with(stem),
        None => word == pattern,
    }
}

/// Whether the pattern words occur consecutively in `words`.
fn contains_phrase(words: &[String], pattern: &[String]) -> bool {
    if pattern.is_empty() || pattern.len() > words.len() {
        return false;
    }
    words
        .windows(pattern.len())
        .any(|w| w.iter().zip(pattern).all(|(t, p)| word_matches(p, t)))
}

/// Pattern words for a title or skill: normalised, last word as a prefix.
fn name_pattern(name: &str) -> Vec<String> {
    let mut words = tokenize(name);
    if let Some(last) = words.last_mut()
        && last.chars().count() >= 3
    {
        last.push('*');
    }
    words
}

fn keyword_pattern(keyword: &str) -> Vec<String> {
    keyword.split_whitespace().map(str::to_lowercase).collect()
}

fn fmt_points(points: u32) -> f64 {
    f64::from(points) / 10.0
}

/// Score in tenths of a point.
fn score(p: &JobProfile, words: &[String], required: &[String]) -> (u32, ProfileMatch) {
    let mut points: u32 = 0;
    let mut reasons: Vec<(u32, String)> = Vec::new();
    let mut matched_skills = Vec::new();
    let mut missing_skills = Vec::new();

    let mut seen_required: Vec<String> = Vec::new();
    for req in required {
        let key = normalize_skill_name(req);
        if key.is_empty() || seen_required.contains(&key) {
            continue;
        }
        seen_required.push(key.clone());
        if let Some(s) = p.spec.skills.iter().find(|s| s.key() == key) {
            let pts = 30 + u32::from(s.level) * 2;
            points += pts;
            matched_skills.push(req.trim().to_string());
            reasons.push((
                pts,
                format!("has the required skill \"{}\" (level {})", s.name, s.level),
            ));
            continue;
        }
        let req_words: Vec<String> = key.split(' ').map(str::to_string).collect();
        let related = p
            .spec
            .skills
            .iter()
            .map(|s| (s.name.clone(), tokenize(&s.name)))
            .chain(
                p.spec
                    .keywords
                    .iter()
                    .map(|k| (k.clone(), keyword_pattern(k))),
            )
            .find(|(_, pat)| contains_phrase(&req_words, pat) || contains_phrase(pat, &req_words));
        match related {
            Some((name, _)) => {
                points += 15;
                matched_skills.push(req.trim().to_string());
                reasons.push((
                    15,
                    format!("required skill \"{}\" is close to \"{name}\"", req.trim()),
                ));
            }
            None => missing_skills.push(req.trim().to_string()),
        }
    }

    if contains_phrase(words, &name_pattern(&p.spec.title)) {
        points += 30;
        reasons.push((30, format!("the work asks for a {}", p.spec.title)));
    }
    for k in &p.spec.keywords {
        let pat = keyword_pattern(k);
        if contains_phrase(words, &pat) {
            let pts = if pat.len() > 1 { 20 } else { 10 };
            points += pts;
            reasons.push((
                pts,
                format!("the work mentions \"{}\"", k.trim_end_matches('*')),
            ));
        }
    }
    for s in &p.spec.skills {
        if contains_phrase(words, &name_pattern(&s.name)) {
            points += 15;
            reasons.push((15, format!("the work needs {} (a core skill)", s.name)));
        }
    }

    // Strongest reasons first; equal ones keep the order they were found in.
    reasons.sort_by_key(|r| std::cmp::Reverse(r.0));
    (
        points,
        ProfileMatch {
            profile_id: p.id.clone(),
            title: p.spec.title.clone(),
            score: fmt_points(points),
            matched_skills,
            missing_skills,
            reasons: reasons.into_iter().map(|(_, r)| r).collect(),
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn w(s: &str) -> Vec<String> {
        tokenize(s)
    }

    #[test]
    fn phrases_match_whole_words_and_prefixes() {
        let words = w("Please reverse-engineer the save-file format!");
        assert!(contains_phrase(
            &words,
            &keyword_pattern("reverse engineer*")
        ));
        assert!(contains_phrase(&words, &keyword_pattern("file format*")));
        assert!(!contains_phrase(&words, &keyword_pattern("form")));
        assert!(contains_phrase(
            &w("engineering work"),
            &name_pattern("Engineer")
        ));
        assert!(!contains_phrase(&w("x"), &[]));
    }

    #[test]
    fn empty_input_matches_nothing() {
        assert!(matching_profiles("", &[]).is_empty());
        assert!(matching_profiles("   ", &["".into()]).is_empty());
    }
}
