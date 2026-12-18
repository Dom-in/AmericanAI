use aai_jobs::{RESEARCHER, REVERSE_ENGINEER, matching_profiles, matching_profiles_in};

fn top(task: &str, skills: &[&str]) -> String {
    let skills: Vec<String> = skills.iter().map(|s| (*s).to_string()).collect();
    let ranked = matching_profiles(task, &skills);
    assert!(!ranked.is_empty(), "nothing matched {task:?}");
    assert!(ranked[0].worth_proposing(), "{task:?}: {:?}", ranked[0]);
    ranked[0].profile_id.clone()
}

#[test]
fn research_tasks_rank_the_researcher_first() {
    for task in [
        "Research the current EU rules on AI liability and cite primary sources",
        "Find out which vector databases support hybrid search and compare them",
        "Investigate competitors' pricing and write a summary with sources",
        "Literature review of papers on retrieval augmented generation",
        "Look into what is known about the safety of this supplement; fact-check the claims",
    ] {
        assert_eq!(top(task, &[]), RESEARCHER, "{task}");
    }
}

#[test]
fn reverse_engineering_tasks_rank_the_reverse_engineer_first() {
    for task in [
        "Reverse engineer the save file format of our old game so the new version can read it",
        "Disassemble the vendor DLL and list its exports so we can write a compatible wrapper",
        "Analyse this firmware binary: headers, strings and imports",
        "Document the undocumented network protocol from the pcap the owner provided",
        "Decompile the legacy executable to understand how it computes checksums",
    ] {
        assert_eq!(top(task, &[]), REVERSE_ENGINEER, "{task}");
    }
}

#[test]
fn required_skills_alone_can_decide() {
    assert_eq!(
        top("Task 42", &["Binary analysis", "Disassembly"]),
        REVERSE_ENGINEER
    );
    assert_eq!(top("Task 43", &["Web research", "Citation"]), RESEARCHER);
    assert_eq!(top("Task 44", &["code review"]), "builtin:code_reviewer");
}

#[test]
fn other_jobs_are_found_too() {
    assert_eq!(
        top(
            "Audit our login code for vulnerabilities (OWASP top 10)",
            &[]
        ),
        "builtin:security_auditor"
    );
    assert_eq!(
        top("Set up the CI pipeline and deploy with Docker", &[]),
        "builtin:devops_engineer"
    );
    assert_eq!(
        top("Write the README and a getting-started guide", &[]),
        "builtin:technical_writer"
    );
    assert_eq!(
        top("Write end-to-end tests and reproduce the checkout bug", &[]),
        "builtin:qa_tester"
    );
    assert_eq!(
        top(
            "Analyse the sales dataset with SQL and report the KPIs by cohort",
            &[]
        ),
        "builtin:data_analyst"
    );
}

#[test]
fn reasons_explain_the_match() {
    let ranked = matching_profiles(
        "Reverse engineer the file format",
        &[
            "Binary analysis".to_string(),
            "Underwater welding".to_string(),
        ],
    );
    let re = ranked
        .iter()
        .find(|m| m.profile_id == REVERSE_ENGINEER)
        .unwrap();
    assert!(re.reasons.iter().any(|r| r.contains("Binary analysis")));
    assert!(re.reasons.iter().any(|r| r.contains("Reverse Engineer")));
    assert_eq!(re.matched_skills, vec!["Binary analysis".to_string()]);
    assert_eq!(re.missing_skills, vec!["Underwater welding".to_string()]);
}

#[test]
fn ranking_is_deterministic_and_sorted() {
    let task = "Research the protocol and write documentation for it";
    let a = matching_profiles(task, &[]);
    let b = matching_profiles(task, &[]);
    assert_eq!(a, b);
    assert!(a.windows(2).all(|w| w[0].score >= w[1].score));
}

#[test]
fn unrelated_text_proposes_nothing() {
    let ranked = matching_profiles("Order flowers for the office party", &[]);
    assert!(ranked.iter().all(|m| !m.worth_proposing()), "{ranked:?}");
}

#[test]
fn custom_profiles_take_part() {
    let mut custom = aai_jobs::builtin_profile(RESEARCHER).unwrap();
    custom.id = "custom:x".into();
    custom.spec.title = "Patent Analyst".into();
    custom.spec.keywords = vec!["patent*".into(), "prior art".into()];
    let ranked = matching_profiles_in(
        &[aai_jobs::builtin_profile(RESEARCHER).unwrap(), custom],
        "Search for prior art before we file the patent",
        &[],
    );
    assert_eq!(ranked[0].profile_id, "custom:x");
}
