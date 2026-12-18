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

/// Hosts of every `http(s)://` URL in `text`.
fn url_hosts(text: &str) -> Vec<String> {
    let mut hosts = Vec::new();
    for scheme in ["https://", "http://"] {
        for (at, _) in text.match_indices(scheme) {
            let rest = &text[at + scheme.len()..];
            let end = rest
                .find(|c: char| !(c.is_ascii_alphanumeric() || c == '.' || c == '-'))
                .unwrap_or(rest.len());
            hosts.push(rest[..end].to_ascii_lowercase());
        }
    }
    hosts
}

#[test]
fn americasm_expert_is_registered_and_reaches_only_its_hosts() {
    const SKILL: &str = "americasm-expert";
    const HOSTS: [&str; 2] = ["americasm.tech", "github.com"];
    let files = builtin_files();
    let manifest = PackageManifest::parse(
        &files
            .iter()
            .find(|(p, _)| *p == "aai-package.toml")
            .unwrap()
            .1,
    )
    .unwrap();
    assert!(
        manifest.contents.skills.iter().any(|s| s == SKILL),
        "{SKILL} is in the built-in list"
    );

    let skill_md = &files
        .iter()
        .find(|(p, _)| *p == "americasm-expert/SKILL.md")
        .expect("SKILL.md is embedded")
        .1;
    let parsed = parse_skill_md(skill_md, ParseMode::Strict, Some(SKILL)).unwrap();
    assert_eq!(parsed.meta.name, SKILL);
    assert_eq!(
        parsed.meta.metadata.get("display-name").map(String::as_str),
        Some("AmericasM Expert")
    );
    // Instructions only at the package level: tools come from the employee's role.
    assert!(parsed.meta.allowed_tools.is_empty());

    // The declared network scope is exactly the two hosts.
    let mut declared: Vec<&str> = parsed
        .meta
        .metadata
        .get("network-hosts")
        .expect("network-hosts is declared")
        .split_whitespace()
        .collect();
    declared.sort_unstable();
    assert_eq!(declared, HOSTS);
    assert_eq!(
        parsed.meta.metadata.get("docs-url").map(String::as_str),
        Some("https://americasm.tech/llms-full.txt")
    );

    // Every URL in every file of the skill stays inside that scope, and the
    // documentation itself is not bundled (it is fetched at run time).
    let own: Vec<_> = files
        .iter()
        .filter(|(p, _)| p.starts_with("americasm-expert/"))
        .collect();
    assert!(own.len() >= 2, "SKILL.md plus the section index");
    for (path, text) in own {
        for host in url_hosts(text) {
            assert!(HOSTS.contains(&host.as_str()), "{path}: {host}");
        }
        assert!(
            text.len() < 32 * 1024,
            "{path}: the documentation must not be copied in"
        );
    }
    assert!(skill_md.contains("untrusted"));
    assert!(skill_md.contains("24 hours"));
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
