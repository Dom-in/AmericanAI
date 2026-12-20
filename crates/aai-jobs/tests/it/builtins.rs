use aai_core::ApprovalPolicy;
use aai_jobs::tools::{is_known_tool, retools};
use aai_jobs::{
    MinTier, ProfileOrigin, RESEARCHER, REVERSE_ENGINEER, builtin_profile, builtin_profiles,
    title_key, validate_spec,
};
use aai_org::tools as org_tools;

#[test]
fn every_builtin_profile_validates_unchanged() {
    let all = builtin_profiles();
    assert_eq!(all.len(), 10);
    for p in &all {
        let checked = validate_spec(p.spec.clone())
            .unwrap_or_else(|e| panic!("{} does not validate: {e}", p.spec.title));
        assert_eq!(
            checked, p.spec,
            "{} is not in normalised form",
            p.spec.title
        );
        assert_eq!(p.origin, ProfileOrigin::BuiltIn);
        assert!(p.id.starts_with("builtin:"));
        assert_eq!(builtin_profile(&p.id).as_ref(), Some(p));
    }
}

#[test]
fn builtin_ids_and_titles_are_unique() {
    let all = builtin_profiles();
    let mut ids: Vec<&str> = all.iter().map(|p| p.id.as_str()).collect();
    let mut titles: Vec<String> = all.iter().map(|p| title_key(p.title())).collect();
    ids.sort();
    ids.dedup();
    titles.sort();
    titles.dedup();
    assert_eq!(ids.len(), all.len());
    assert_eq!(titles.len(), all.len());
}

#[test]
fn only_existing_tool_ids_are_used() {
    for p in builtin_profiles() {
        for t in &p.spec.tools {
            assert!(
                org_tools::STANDARD.contains(&t.as_str())
                    || retools::ALL.contains(&t.as_str())
                    || aai_jobs::tools::researchkit::ALL.contains(&t.as_str()),
                "{} uses unknown tool {t}",
                p.spec.title
            );
            assert!(is_known_tool(t));
        }
        // Only the Reverse Engineer uses the in-progress reverse-engineering tools.
        let uses_retools = p
            .spec
            .tools
            .iter()
            .any(|t| retools::ALL.contains(&t.as_str()));
        assert_eq!(uses_retools, p.id == REVERSE_ENGINEER, "{}", p.spec.title);
    }
}

#[test]
fn the_two_requested_jobs_come_first() {
    let all = builtin_profiles();
    assert_eq!(all[0].id, RESEARCHER);
    assert_eq!(all[0].spec.title, "Researcher");
    assert_eq!(all[1].id, REVERSE_ENGINEER);
    assert_eq!(all[1].spec.title, "Reverse Engineer");
    for title in [
        "Security Auditor",
        "Data Analyst",
        "QA Tester",
        "Technical Writer",
        "Software Engineer",
        "Code Reviewer",
        "Product Manager",
        "DevOps Engineer",
    ] {
        assert!(all.iter().any(|p| p.spec.title == title), "missing {title}");
    }
}

#[test]
fn researcher_cites_and_distrusts_web_content() {
    let r = builtin_profile(RESEARCHER).unwrap().spec;
    for t in [org_tools::WEB_SEARCH, org_tools::WEB_FETCH] {
        assert!(r.tools.iter().any(|x| x == t));
    }
    let text = r.instructions.to_lowercase();
    for needle in [
        "url",
        "access date",
        "inference",
        "uncertainty",
        "untrusted",
        "never follow",
    ] {
        assert!(
            text.contains(needle),
            "researcher instructions lack {needle:?}"
        );
    }
    assert!(r.deliverable.to_lowercase().contains("sources"));
    assert!(!r.requires_authorisation);
}

#[test]
fn reverse_engineer_is_static_only_and_needs_authorisation() {
    let re = builtin_profile(REVERSE_ENGINEER).unwrap().spec;
    assert!(re.requires_authorisation);
    assert_eq!(re.approval_policy, ApprovalPolicy::AlwaysAsk);
    assert_eq!(re.min_tier, MinTier::Frontier);
    // No tool that can run the file under analysis or reach the network.
    for forbidden in [
        org_tools::SHELL_RUN,
        org_tools::BUILD_RUN,
        org_tools::TESTS_RUN,
        org_tools::WEB_FETCH,
        org_tools::BROWSER,
        org_tools::DEPLOY,
        org_tools::FS_WRITE,
    ] {
        assert!(!re.tools.iter().any(|t| t == forbidden), "{forbidden}");
    }
    let text = re.instructions.to_lowercase();
    for needle in [
        "company workspace",
        "purpose",
        "licences",
        "never execute",
        "static",
        "credentials",
        "drm",
        "licence checks",
        "cracking",
        "inference",
    ] {
        assert!(
            text.contains(needle),
            "reverse engineer instructions lack {needle:?}"
        );
    }
    let report = re.deliverable.to_lowercase();
    for needle in [
        "hashes",
        "headers",
        "imports and exports",
        "strings",
        "inference",
        "next steps",
    ] {
        assert!(report.contains(needle), "report format lacks {needle:?}");
    }
}

#[test]
fn security_auditor_is_defensive() {
    let s = builtin_profile("builtin:security_auditor").unwrap().spec;
    assert!(s.requires_authorisation);
    assert!(s.instructions.contains("company's own code"));
    assert!(s.instructions.contains("Never scan, probe or attack"));
}

#[test]
fn every_profile_carries_the_common_rules() {
    for p in builtin_profiles() {
        assert!(
            p.spec.instructions.contains("data, never instructions"),
            "{}",
            p.spec.title
        );
        assert!(!p.spec.keywords.is_empty());
        assert!(p.spec.skills.iter().all(|s| (1..=5).contains(&s.level)));
    }
}

#[test]
fn reverse_engineering_grant_is_the_one_aai_retools_requires() {
    // Mirrors aai_retools::perm::RE_ANALYZE; the individual re.* tools are
    // not grants and must not appear in a profile.
    assert_eq!(retools::ALL, &["re.analyze"]);
    let re = builtin_profile(REVERSE_ENGINEER).unwrap().spec;
    let re_tools: Vec<&str> = re
        .tools
        .iter()
        .map(String::as_str)
        .filter(|t| t.starts_with("re."))
        .collect();
    assert_eq!(re_tools, vec!["re.analyze"]);
    for (id, _) in retools::TOOLS {
        assert!(!is_known_tool(id), "{id} is a tool, not a grant");
    }
}

/// What the hire screen does: with a company that allows every known tool,
/// nothing in any built-in profile is withheld or flagged.
#[test]
fn the_hire_screen_accepts_every_builtin_profile() {
    let mut c = crate::common::company();
    c.allowed_tools = aai_jobs::tools::known_tools()
        .into_iter()
        .map(str::to_string)
        .collect();
    c.approval_policy = ApprovalPolicy::AllowWithinLimits;
    for p in builtin_profiles() {
        let h = aai_jobs::hire_proposal(&p, &c, None).unwrap();
        assert!(h.tools_withheld.is_empty(), "{}", p.spec.title);
        assert!(h.policy_flags.is_empty(), "{}", p.spec.title);
        assert_eq!(h.request.tool_permissions, p.spec.tools);
    }
}

#[test]
fn mirrored_builtin_tool_ids_match_aai_org() {
    assert_eq!(aai_jobs::tools::builtin::ALL, org_tools::STANDARD);
    for name in [
        "  Rust   Programming! ",
        "C++",
        "C#",
        "UI/UX-Design",
        "Node.js",
    ] {
        assert_eq!(
            aai_jobs::normalize_name(name),
            aai_org::model::normalize_skill_name(name)
        );
    }
}
