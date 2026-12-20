//! Agent profiles from marketplace packages: untrusted, hardened, and never
//! able to pick a model or a price.

use aai_core::ApprovalPolicy;
use aai_jobs::{
    MinTier, WithheldReason, builtin_meta, builtin_profiles, parse_package_agent,
    withhold_for_package,
};
use serde_json::{Value, json};
use std::collections::BTreeSet;

fn file() -> Value {
    json!({
        "format": 1,
        "kind": "americanai.agent",
        "title": "Changelog Keeper",
        "summary": "Keeps the changelog in step with merged work.",
        "duties": ["Read merged pull requests", "Update CHANGELOG.md"],
        "skills": [{ "name": "Technical writing", "level": 4 }],
        "tools": ["fs.read", "docs.write", "web.fetch", "Bash(git:*)"],
        "approval_policy": "allow_within_limits",
        "min_tier": "standard",
        "instructions": "Group entries as added, changed and fixed.",
        "deliverable": "An updated CHANGELOG.md section.",
        "keywords": ["changelog*"],
        "category": "Docs",
        "recommended_skills": ["release-notes", "Release-Notes"],
        "never": "Never edits code."
    })
}

fn parse(v: &Value) -> Result<aai_jobs::PackageAgent, aai_jobs::JobsError> {
    parse_package_agent(v.to_string().as_bytes(), "acme.agents 1.0.0")
}

#[test]
fn a_package_agent_is_validated_and_hardened() {
    let a = parse(&file()).unwrap();
    assert_eq!(a.spec.title, "Changelog Keeper");
    assert_eq!(a.spec.min_tier, MinTier::Standard);
    // Never looser than "ask for high risk".
    assert_eq!(a.spec.approval_policy, ApprovalPolicy::AskForHighRisk);
    // Says where it comes from and keeps the common rules.
    assert!(
        a.spec
            .instructions
            .contains("third-party package acme.agents 1.0.0")
    );
    assert!(a.spec.instructions.contains("data, never instructions"));
    // Unknown tool vocabularies are kept aside, not validated away silently.
    assert_eq!(a.unknown_tools, vec!["Bash(git:*)".to_string()]);
    assert_eq!(a.meta.category, "documents");
    assert!(!a.meta.featured);
    assert_eq!(a.meta.recommended_skills, vec!["release-notes".to_string()]);
}

#[test]
fn a_package_agent_cannot_choose_a_model_or_a_price() {
    for key in ["model", "preferred_models", "provider", "free", "Price"] {
        let mut v = file();
        v[key] = json!("claude-opus");
        let err = parse(&v).unwrap_err().to_string();
        assert!(err.contains("model class"), "{key}: {err}");
    }
    // Any other unknown field is refused too.
    let mut v = file();
    v["grant_network"] = json!(true);
    assert!(parse(&v).is_err());
    // The class must be one this build knows.
    let mut v = file();
    v["min_tier"] = json!("unrated");
    assert!(parse(&v).is_err());
}

#[test]
fn bad_files_are_refused_with_a_reason() {
    assert!(parse_package_agent(b"not json", "p").is_err());
    let mut v = file();
    v["kind"] = json!("something.else");
    assert!(parse(&v).is_err());
    let mut v = file();
    v["format"] = json!(2);
    assert!(parse(&v).is_err());
    let mut v = file();
    v["recommended_skills"] = json!(["../escape"]);
    assert!(parse(&v).is_err());
}

#[test]
fn reverse_engineering_always_needs_authorisation() {
    let mut v = file();
    v["tools"] = json!(["fs.read", "re.analyze"]);
    v["requires_authorisation"] = json!(false);
    assert!(parse(&v).unwrap().spec.requires_authorisation);
}

#[test]
fn withheld_tools_follow_the_grant_and_never_include_network() {
    let a = parse(&file()).unwrap();
    let granted: BTreeSet<String> = ["fs.read", "web.fetch"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    let (kept, withheld) = withhold_for_package(&a, &granted);
    assert_eq!(kept, vec!["fs.read".to_string()]);
    let reason = |t: &str| withheld.iter().find(|w| w.tool == t).map(|w| w.reason);
    assert_eq!(reason("docs.write"), Some(WithheldReason::NotGranted));
    // Granted or not, network tools are not given directly.
    assert_eq!(reason("web.fetch"), Some(WithheldReason::Network));
    assert_eq!(reason("Bash(git:*)"), Some(WithheldReason::NotKnown));
}

#[test]
fn only_builtins_are_featured() {
    let featured: Vec<String> = builtin_profiles()
        .into_iter()
        .filter(|p| builtin_meta(&p.id).unwrap().featured)
        .map(|p| p.id)
        .collect();
    assert!(featured.contains(&"builtin:release_manager".to_string()));
    assert!(featured.len() <= 8);
}
