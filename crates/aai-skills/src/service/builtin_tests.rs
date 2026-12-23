//! Checks of the embedded built-in skills.

use super::*;
use crate::manifest::PackageManifest;
use crate::scan::{Severity, scan_text_findings};
use crate::skill::{ParseMode, parse_skill_md};

#[test]
fn embedded_manifest_matches_the_constants_and_requests_nothing() {
    let files = builtin_files();
    let manifest = PackageManifest::parse(
        &files
            .iter()
            .find(|(p, _)| *p == "aai-package.toml")
            .unwrap()
            .1,
    )
    .unwrap();
    assert_eq!(manifest.id, BUILTIN_PACKAGE_ID);
    assert_eq!(manifest.version, BUILTIN_VERSION);
    assert!(manifest.permissions.is_empty());
    let declared: Vec<String> = manifest
        .contents
        .skills
        .iter()
        .map(|s| format!("{s}/SKILL.md"))
        .collect();
    let embedded: Vec<&str> = files
        .iter()
        .map(|(p, _)| *p)
        .filter(|p| p.ends_with("/SKILL.md"))
        .collect();
    assert_eq!(
        declared, embedded,
        "every embedded skill is declared and vice versa"
    );
}

#[test]
fn moved_skills_are_not_built_in_and_are_listed_for_download() {
    let index = crate::official::OfficialIndex::embedded();
    for skill in MOVED_BUILTINS {
        let dir = format!("{skill}/");
        assert!(!builtin_files().iter().any(|(p, _)| p.starts_with(&dir)));
        assert!(!BUILTIN_DEFAULT_ON.contains(skill));
        assert!(index.get(skill).is_some(), "{skill} can be downloaded");
    }
}

#[test]
fn every_builtin_skill_is_strictly_valid_and_scans_clean() {
    for (path, text) in builtin_files() {
        if let Some(dir) = path.strip_suffix("/SKILL.md") {
            let parsed = parse_skill_md(&text, ParseMode::Strict, Some(dir))
                .unwrap_or_else(|e| panic!("{path}: {e:?}"));
            assert!(parsed.warnings.is_empty(), "{path}: {:?}", parsed.warnings);
            assert!(
                parsed.meta.allowed_tools.is_empty(),
                "{path} must not ask for tools"
            );
            assert!(
                parsed.meta.description.contains("Use when"),
                "{path}: the description should say when to use the skill"
            );
            assert!(text.lines().count() < 200, "{path} should stay compact");
        }
        let findings = scan_text_findings(path, &text);
        assert!(
            findings.iter().all(|f| f.severity < Severity::Medium),
            "{path}: {findings:#?}"
        );
    }
}

/// The slug stays `working-in-americanai`, because installed copies,
/// assignments and the tool names employees' permissions use refer to it;
/// the name shown on Marketplace › Skills and the Skills page is RivoBot's.
#[test]
fn working_in_rivobot_keeps_its_slug_and_shows_the_new_name() {
    const SKILL: &str = "working-in-americanai";
    let files = builtin_files();
    let skill_md = &files
        .iter()
        .find(|(p, _)| *p == "working-in-americanai/SKILL.md")
        .expect("SKILL.md is embedded")
        .1;
    let parsed = parse_skill_md(skill_md, ParseMode::Strict, Some(SKILL)).unwrap();
    assert_eq!(parsed.meta.name, SKILL);
    assert_eq!(
        crate::market::display_name(SKILL, &parsed.meta.metadata),
        "Working in RivoBot"
    );
    assert!(BUILTIN_DEFAULT_ON.contains(&SKILL) && BUILTIN_FEATURED.contains(&SKILL));
}

/// Token-frugal working is loaded for every employee, so it must stay cheap.
#[test]
fn token_frugal_working_is_compact_and_requests_nothing() {
    const SKILL: &str = "token-frugal-working";
    /// Budget for the loaded instructions, at about 4 characters per token.
    const BODY_BUDGET_TOKENS: usize = 350;
    /// The catalogue line is carried in every prompt; keep it to a sentence or two.
    const DESCRIPTION_BUDGET_TOKENS: usize = 50;
    let approx_tokens = |text: &str| text.chars().count().div_ceil(4);

    let files = builtin_files();
    let skill_md = &files
        .iter()
        .find(|(p, _)| *p == "token-frugal-working/SKILL.md")
        .expect("SKILL.md is embedded")
        .1;
    let parsed = parse_skill_md(skill_md, ParseMode::Strict, Some(SKILL)).unwrap();
    assert_eq!(parsed.meta.name, SKILL);
    assert_eq!(
        parsed.meta.metadata.get("display-name").map(String::as_str),
        Some("Token-frugal working")
    );
    // No tools, hosts or scripts: instructions only.
    assert!(parsed.meta.allowed_tools.is_empty());
    assert!(!parsed.meta.metadata.contains_key("network-hosts"));
    assert!(
        !files
            .iter()
            .any(|(p, _)| p.starts_with("token-frugal-working/") && !p.ends_with("/SKILL.md")),
        "no bundled files or scripts"
    );

    let body = approx_tokens(&parsed.body);
    assert!(
        body < BODY_BUDGET_TOKENS,
        "instructions cost about {body} tokens, budget {BODY_BUDGET_TOKENS}"
    );
    let description = approx_tokens(&parsed.meta.description);
    assert!(
        description < DESCRIPTION_BUDGET_TOKENS,
        "description costs about {description} tokens, budget {DESCRIPTION_BUDGET_TOKENS}"
    );
}
