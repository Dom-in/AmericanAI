//! The review inbox's risk rank: fixed points, documented reasons, and the
//! same answer for the same facts.

use aai_core::RiskLevel;
use aai_digest::review_risk::{
    PathKind, ReviewFacts, RiskFactor, TestEvidence, classify_path, rank, unified_lines_changed,
};

fn paths(list: &[&str]) -> Vec<String> {
    list.iter().map(|p| p.to_string()).collect()
}

#[test]
fn a_low_risk_read_with_nothing_else_ranks_low_and_says_why() {
    let r = rank(&ReviewFacts {
        risk_class: Some(RiskLevel::Low),
        ..Default::default()
    });
    assert_eq!(r.score, 0);
    assert_eq!(r.level, RiskLevel::Low);
    assert_eq!(r.reasons.len(), 1);
    assert_eq!(
        r.reasons[0].factor,
        RiskFactor::RiskClass {
            level: RiskLevel::Low
        }
    );
}

#[test]
fn secrets_ci_and_deletes_add_their_documented_points() {
    let r = rank(&ReviewFacts {
        risk_class: Some(RiskLevel::Medium),
        paths: paths(&[
            "app/.env",
            ".github/workflows/ci.yml",
            "Cargo.lock",
            "crates/aai-storage/migrations/0001_init.sql",
            "src/main.rs",
        ]),
        deleted_files: 3,
        ..Default::default()
    });
    // medium 10 + deletes 15+2*2 + secret 30 + ci 20 + dependency 10 + migration 10 + 5 files 8
    assert_eq!(r.score, 10 + 19 + 30 + 20 + 10 + 10 + 8);
    assert_eq!(r.level, RiskLevel::Critical);
    // Highest points first.
    assert!(matches!(
        r.reasons[0].factor,
        RiskFactor::SensitivePaths {
            kind: PathKind::Secret,
            ..
        }
    ));
    let points: Vec<u32> = r.reasons.iter().map(|x| x.points).collect();
    let mut sorted = points.clone();
    sorted.sort_by_key(|p| std::cmp::Reverse(*p));
    assert_eq!(points, sorted);
}

#[test]
fn the_level_never_drops_below_the_held_actions_own_class() {
    let r = rank(&ReviewFacts {
        risk_class: Some(RiskLevel::Critical),
        ..Default::default()
    });
    assert_eq!(r.score, 40);
    assert_eq!(r.level, RiskLevel::Critical);
}

#[test]
fn untested_failed_and_contradicted_work_is_ranked_up() {
    let untested = rank(&ReviewFacts {
        paths: paths(&["src/lib.rs"]),
        tests: TestEvidence::NotRun,
        ..Default::default()
    });
    assert_eq!(untested.score, 10);
    assert!(
        untested
            .reasons
            .iter()
            .any(|r| r.factor == RiskFactor::NoTests)
    );

    let failed = rank(&ReviewFacts {
        paths: paths(&["src/lib.rs"]),
        tests: TestEvidence::Failed,
        contradicted_claims: 1,
        unconfirmed_calls: 2,
        ..Default::default()
    });
    assert_eq!(failed.score, 20 + 15 + 10);
    assert_eq!(failed.level, RiskLevel::High);

    let passed = rank(&ReviewFacts {
        paths: paths(&["src/lib.rs"]),
        tests: TestEvidence::Passed,
        ..Default::default()
    });
    assert_eq!(passed.score, 0);
    assert!(passed.reasons.is_empty());
}

#[test]
fn size_bands_and_unmeasured_files() {
    let big = rank(&ReviewFacts {
        paths: (0..25).map(|i| format!("src/f{i}.rs")).collect(),
        lines_changed: Some(1200),
        unmeasured_files: 2,
        ..Default::default()
    });
    assert_eq!(big.score, 15 + 15);
    assert!(
        big.reasons
            .iter()
            .any(|r| r.factor == RiskFactor::SizeUnknown { files: 2 } && r.points == 0)
    );
    let small = rank(&ReviewFacts {
        paths: paths(&["a.rs", "A.rs", "a.rs"]),
        lines_changed: Some(199),
        ..Default::default()
    });
    assert_eq!(small.score, 0);
}

#[test]
fn the_same_facts_always_give_the_same_rank() {
    let facts = ReviewFacts {
        risk_class: Some(RiskLevel::High),
        action_deletes: true,
        action_reaches_outside: true,
        paths: paths(&["id_rsa", "package.json"]),
        ..Default::default()
    };
    let a = rank(&facts);
    for _ in 0..5 {
        assert_eq!(rank(&facts), a);
    }
    assert_eq!(a.score, 25 + 20 + 10 + 30 + 10);
    let json = serde_json::to_value(&a).unwrap();
    assert_eq!(json["level"], "critical");
    assert_eq!(json["reasons"][0]["factor"], "sensitive_paths");
    assert_eq!(json["reasons"][0]["kind"], "secret");
    assert_eq!(json["reasons"][0]["points"], 30);
}

#[test]
fn paths_are_classified_case_and_separator_insensitively() {
    for (path, kind) in [
        (".env", Some(PathKind::Secret)),
        ("config/.env.production", Some(PathKind::Secret)),
        ("C:\\Users\\me\\.ssh\\config", Some(PathKind::Secret)),
        ("certs/server.PEM", Some(PathKind::Secret)),
        ("deploy/credentials.json", Some(PathKind::Secret)),
        (".github\\workflows\\release.yml", Some(PathKind::Ci)),
        (".gitlab-ci.yml", Some(PathKind::Ci)),
        ("apps/desktop/pnpm-lock.yaml", Some(PathKind::Dependency)),
        ("requirements-dev.txt", Some(PathKind::Dependency)),
        ("db/migrations/0002.sql", Some(PathKind::Migration)),
        ("src/environment.rs", None),
        ("docs/keys.md", None),
        ("", None),
    ] {
        assert_eq!(classify_path(path), kind, "{path}");
    }
}

#[test]
fn only_hunk_lines_are_counted_as_changed() {
    let diff = "--- a/x.sql\n+++ b/x.sql\n@@ -1,3 +1,3 @@\n keep\n--- an old comment\n+-- a new comment\n+added\n";
    assert_eq!(unified_lines_changed(diff), 3);
    assert_eq!(unified_lines_changed(""), 0);
}

#[test]
fn an_outside_agents_changes_are_never_low_read_or_not() {
    let changed = rank(&ReviewFacts {
        outside_agent_files: 1,
        tests: TestEvidence::Passed,
        ..Default::default()
    });
    let unknown = rank(&ReviewFacts {
        files_unknown: true,
        ..Default::default()
    });
    for r in [&changed, &unknown] {
        assert_eq!((r.score, r.level), (15, RiskLevel::Medium));
    }
    let json = serde_json::to_value(&unknown).unwrap();
    assert_eq!(json["reasons"][0]["factor"], "files_unknown");
    let nothing = rank(&ReviewFacts::default());
    assert_eq!(nothing.level, RiskLevel::Low);
}
