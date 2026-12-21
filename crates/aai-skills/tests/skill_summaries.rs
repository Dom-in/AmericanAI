//! Every skill AmericanAI ships or offers has its card summary in every
//! language of the app, made from the skill's current English line, and no
//! translation is left for a skill that is gone.
//!
//! When a skill's "Use when…" line changes, this test fails until the entry in
//! `data/skill-summaries.json` is translated again and its `en` line updated.

use aai_skills::OfficialIndex;
use aai_skills::market::{
    SUMMARY_LOCALES, first_party_summaries, first_party_summary_skills, first_party_summary_source,
    use_when,
};
use aai_skills::{ParseMode, SKILL_FILE, parse_skill_md};
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

/// Skill name -> its current English card summary.
fn own_skills() -> BTreeMap<String, String> {
    let builtin = Path::new(env!("CARGO_MANIFEST_DIR")).join("builtin");
    let mut skills = BTreeMap::new();
    for dir in fs::read_dir(builtin).unwrap() {
        let dir = dir.unwrap().path();
        let file = dir.join(SKILL_FILE);
        if !file.is_file() {
            continue;
        }
        let name = dir.file_name().unwrap().to_str().unwrap().to_string();
        let parsed = parse_skill_md(
            &fs::read_to_string(&file).unwrap(),
            ParseMode::Compatible,
            Some(&name),
        )
        .unwrap_or_else(|e| panic!("{name}: {e:?}"));
        skills.insert(name, use_when(&parsed.meta.description));
    }
    for s in &OfficialIndex::embedded().skills {
        skills.insert(s.id.clone(), use_when(&s.description));
    }
    skills
}

#[test]
fn every_own_skill_has_a_current_summary_in_every_language() {
    let skills = own_skills();
    assert!(skills.len() > 40, "{} skills found", skills.len());
    for (skill, english) in &skills {
        assert_eq!(
            first_party_summary_source(skill),
            Some(english.as_str()),
            "{skill}: its English summary changed since it was translated; translate it again \
             in data/skill-summaries.json and update its \"en\" line"
        );
        let summaries = first_party_summaries(skill, english);
        for locale in SUMMARY_LOCALES {
            let text = summaries
                .get(locale)
                .unwrap_or_else(|| panic!("{skill} has no {locale} summary"));
            assert!(
                !text.trim().is_empty() && text.chars().count() <= 300,
                "{skill}: {locale} summary is empty or too long"
            );
        }
        assert_eq!(
            summaries.len(),
            SUMMARY_LOCALES.len(),
            "{skill}: unknown locale"
        );
    }
    for listed in first_party_summary_skills() {
        assert!(
            skills.contains_key(listed),
            "{listed} is translated but not shipped"
        );
    }
}

#[test]
fn a_changed_english_line_shows_english() {
    let (skill, english) = own_skills().into_iter().next().unwrap();
    assert!(!first_party_summaries(&skill, &english).is_empty());
    assert!(first_party_summaries(&skill, "Use when something else entirely.").is_empty());
}

#[test]
fn other_skills_have_no_translations() {
    assert!(first_party_summaries("someone-elses-skill", "Use when anything.").is_empty());
}
