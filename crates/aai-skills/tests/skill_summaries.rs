//! Every skill AmericanAI ships or offers has its card summary in every
//! language of the app, and no translation is left for a skill that is gone.

use aai_skills::OfficialIndex;
use aai_skills::market::{SUMMARY_LOCALES, first_party_summaries, first_party_summary_skills};
use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

fn own_skills() -> BTreeSet<String> {
    let builtin = Path::new(env!("CARGO_MANIFEST_DIR")).join("builtin");
    let mut skills: BTreeSet<String> = fs::read_dir(builtin)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.join("SKILL.md").is_file())
        .map(|p| p.file_name().unwrap().to_str().unwrap().to_string())
        .collect();
    skills.extend(
        OfficialIndex::embedded()
            .skills
            .iter()
            .map(|s| s.id.clone()),
    );
    skills
}

#[test]
fn every_own_skill_has_a_summary_in_every_language() {
    let skills = own_skills();
    assert!(skills.len() > 40, "{} skills found", skills.len());
    for skill in &skills {
        let summaries = first_party_summaries(skill);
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
            skills.contains(listed),
            "{listed} is translated but not shipped"
        );
    }
}

#[test]
fn other_skills_have_no_translations() {
    assert!(first_party_summaries("someone-elses-skill").is_empty());
}
