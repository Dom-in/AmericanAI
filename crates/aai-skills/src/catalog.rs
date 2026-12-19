//! Progressive disclosure, level one: the catalogue.
//!
//! Skills are cheap because an agent's prompt carries only a line per skill —
//! name and description — and the full instructions are loaded on demand.
//! This module turns a set of skills into that compact listing under a token
//! budget, and offers a small lexical ranking for "which skills look relevant
//! to this task".
//!
//! Both are pure functions over [`SkillInfo`]; the service decides which
//! skills an employee may see.

use crate::model::{SkillInfo, SkillRef};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// First line of every rendered catalogue.
pub const CATALOG_HEADER: &str =
    "Skills available on request (load one by name when a task matches its description):";

/// Description lengths tried, in order, when the full text does not fit the budget.
const DESCRIPTION_CAPS: [usize; 5] = [usize::MAX, 400, 240, 140, 80];

/// Conservative token estimate used when the caller supplies no tokenizer:
/// one token per three UTF-8 bytes, rounded up.
///
/// English prose averages about four bytes per token with current model
/// tokenizers, so this over-estimates for typical text. It is an estimate,
/// not a count: for an exact budget pass the model's own counter to
/// `catalog_for_with`.
pub fn estimate_tokens(text: &str) -> usize {
    text.len().div_ceil(3)
}

/// One catalogue line.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CatalogEntry {
    pub skill: SkillRef,
    /// The name to show the model: the bare skill name, or `package/name`
    /// when two visible skills share a name.
    pub display_name: String,
    /// Description as rendered: single line, possibly shortened to fit.
    pub description: String,
    /// True when `description` was shortened.
    pub truncated: bool,
}

/// A rendered catalogue that fits its budget.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Catalog {
    pub entries: Vec<CatalogEntry>,
    /// Skills that did not fit, in catalogue order.
    pub omitted: Vec<SkillRef>,
    /// Text for the system prompt; empty when there are no entries. Third-party
    /// descriptions are included as written (flattened to one line).
    pub text: String,
    /// Tokens `text` costs according to the counter used.
    pub tokens: usize,
    pub budget: usize,
}

/// Collapse a description to one line and remove control characters, so an
/// entry cannot break out of its line in the prompt.
fn one_line(text: &str) -> String {
    text.split_whitespace()
        .map(|w| w.chars().filter(|c| !c.is_control()).collect::<String>())
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

fn shorten(text: &str, cap: usize) -> (String, bool) {
    if text.chars().count() <= cap {
        return (text.to_string(), false);
    }
    let cut: String = text.chars().take(cap.saturating_sub(1)).collect();
    (format!("{}…", cut.trim_end()), true)
}

fn render(entries: &[CatalogEntry], omitted: usize) -> String {
    if entries.is_empty() {
        return String::new();
    }
    let mut text = String::from(CATALOG_HEADER);
    for e in entries {
        text.push_str("\n- ");
        text.push_str(&e.display_name);
        text.push_str(": ");
        text.push_str(&e.description);
    }
    if omitted > 0 {
        text.push_str(&format!("\n({omitted} more not listed)"));
    }
    text
}

/// Build the catalogue for `skills` within `budget` tokens as measured by `count`.
///
/// Order is deterministic: by skill name, then package id. The result never
/// exceeds the budget: descriptions are shortened uniformly first, and if the
/// list still does not fit, skills are dropped from the end and reported in
/// `omitted`. A budget too small for even the header yields an empty text.
pub fn build_catalog(
    skills: &[SkillInfo],
    budget: usize,
    count: &dyn Fn(&str) -> usize,
) -> Catalog {
    let mut sorted: Vec<&SkillInfo> = skills.iter().collect();
    sorted.sort_by(|a, b| {
        a.skill
            .name
            .cmp(&b.skill.name)
            .then_with(|| a.skill.package_id.cmp(&b.skill.package_id))
    });
    sorted.dedup_by(|a, b| a.skill == b.skill);

    let mut name_counts: BTreeMap<&str, usize> = BTreeMap::new();
    for s in &sorted {
        *name_counts.entry(s.skill.name.as_str()).or_default() += 1;
    }
    let entries_at = |cap: usize| -> Vec<CatalogEntry> {
        sorted
            .iter()
            .map(|s| {
                let (description, truncated) = shorten(&one_line(&s.description), cap);
                let ambiguous = name_counts.get(s.skill.name.as_str()).copied().unwrap_or(0) > 1;
                CatalogEntry {
                    skill: s.skill.clone(),
                    display_name: if ambiguous {
                        s.skill.qualified()
                    } else {
                        s.skill.name.clone()
                    },
                    description,
                    truncated,
                }
            })
            .collect()
    };

    // 1. Everything, with progressively shorter descriptions.
    for cap in DESCRIPTION_CAPS {
        let entries = entries_at(cap);
        let text = render(&entries, 0);
        let tokens = count(&text);
        if tokens <= budget {
            return Catalog {
                entries,
                omitted: Vec::new(),
                text,
                tokens,
                budget,
            };
        }
    }
    // 2. Shortest descriptions, as many skills as fit.
    let all = entries_at(DESCRIPTION_CAPS[DESCRIPTION_CAPS.len() - 1]);
    for keep in (1..all.len()).rev() {
        let text = render(&all[..keep], all.len() - keep);
        let tokens = count(&text);
        if tokens <= budget {
            let omitted = all[keep..].iter().map(|e| e.skill.clone()).collect();
            return Catalog {
                entries: all[..keep].to_vec(),
                omitted,
                text,
                tokens,
                budget,
            };
        }
    }
    Catalog {
        entries: Vec::new(),
        omitted: all.into_iter().map(|e| e.skill).collect(),
        text: String::new(),
        tokens: 0,
        budget,
    }
}

/// A skill with its relevance to a task description.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RankedSkill {
    pub skill: SkillRef,
    /// Higher is more relevant. Only comparable within one call.
    pub score: f64,
    /// Task terms that matched, for explaining the suggestion.
    pub matched_terms: Vec<String>,
}

const STOPWORDS: &[&str] = &[
    "a", "an", "and", "are", "as", "at", "be", "but", "by", "can", "do", "for", "from", "has",
    "have", "how", "i", "if", "in", "into", "is", "it", "its", "me", "my", "need", "needs", "of",
    "on", "or", "our", "please", "should", "so", "that", "the", "their", "them", "then", "there",
    "these", "this", "to", "up", "us", "use", "used", "using", "want", "was", "we", "what", "when",
    "which", "who", "will", "with", "would", "you", "your",
];

/// Lowercased word stems of a text, without stopwords.
fn terms(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(|w| w.to_lowercase())
        .filter(|w| !STOPWORDS.contains(&w.as_str()) && w.chars().count() > 1)
        .map(|w| stem(&w))
        .collect()
}

/// Very light suffix stripping so "reviewing", "reviews" and "review" meet.
fn stem(word: &str) -> String {
    if !word.is_ascii() {
        return word.to_string();
    }
    for suffix in ["ations", "ation", "ings", "ing", "ies", "ed", "es", "s"] {
        if let Some(base) = word.strip_suffix(suffix)
            && base.len() >= 3
        {
            return if suffix == "ies" {
                format!("{base}y")
            } else {
                base.trim_end_matches('e').to_string()
            };
        }
    }
    // "triage"/"triaging" and "merge"/"merging" should meet.
    match word.strip_suffix('e') {
        Some(base) if base.len() >= 3 => base.to_string(),
        _ => word.to_string(),
    }
}

/// Rank skills against a task description.
///
/// Scoring is lexical: shared word stems between the task and each skill's
/// name and description, weighted so that rarer terms and name matches count
/// more. Skills with no shared term are left out.
///
/// Limits, stated plainly: this has no understanding of meaning. Synonyms
/// ("defect" vs "bug"), paraphrases and other languages do not match; a
/// description stuffed with keywords ranks well whether or not the skill is
/// any good. Use it to shortlist, and let the model choose from the catalogue.
pub fn rank_skills(skills: &[SkillInfo], task: &str, limit: usize) -> Vec<RankedSkill> {
    let query: BTreeSet<String> = terms(task).into_iter().collect();
    if query.is_empty() || skills.is_empty() {
        return Vec::new();
    }
    let docs: Vec<(BTreeSet<String>, BTreeSet<String>)> = skills
        .iter()
        .map(|s| {
            (
                terms(&s.skill.name).into_iter().collect(),
                terms(&s.description).into_iter().collect(),
            )
        })
        .collect();
    let n = skills.len() as f64;
    let mut ranked: Vec<RankedSkill> = Vec::new();
    for (skill, (name_terms, desc_terms)) in skills.iter().zip(&docs) {
        let mut score = 0.0;
        let mut matched = Vec::new();
        for term in &query {
            let in_name = name_terms.contains(term);
            let in_desc = desc_terms.contains(term);
            if !in_name && !in_desc {
                continue;
            }
            let containing = docs
                .iter()
                .filter(|(a, b)| a.contains(term) || b.contains(term))
                .count() as f64;
            let idf = ((n + 1.0) / (containing + 1.0)).ln() + 1.0;
            score += idf * (if in_name { 2.0 } else { 0.0 } + if in_desc { 1.0 } else { 0.0 });
            matched.push(term.clone());
        }
        if score > 0.0 {
            ranked.push(RankedSkill {
                skill: skill.skill.clone(),
                score,
                matched_terms: matched,
            });
        }
    }
    ranked.sort_by(|a, b| {
        b.score
            .total_cmp(&a.score)
            .then_with(|| a.skill.cmp(&b.skill))
    });
    ranked.truncate(limit);
    ranked
}

#[cfg(test)]
#[path = "catalog_tests.rs"]
mod tests;
